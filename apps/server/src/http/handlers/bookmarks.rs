//! Saved views of a collection (`/admin/bookmarks`). Everyone with panel
//! access saves personal views of the collections they may read; platform
//! super admins share views with a role or with everyone.
use std::collections::BTreeMap;

use laravel::prelude::*;
use majan_core::bookmark::{self, Scope, View, Viewer};
use majan_core::schema::is_system_collection;
use serde::Deserialize;
use serde_json::{Value, json};

use crate::http::error;
use crate::http::handlers::items::admin_principal;
use crate::models::Admin;
use crate::services::bookmarks;
use crate::services::data::DataService;
use crate::services::engine::Engine;

fn viewer(a: &Admin) -> Viewer {
    Viewer {
        admin: a.id,
        role: a.role.clone(),
        tenant: a.tenant_id,
        platform: crate::services::tenancy::require_platform(a.super_admin, a.tenant_id).is_ok(),
    }
}

fn data<'a>(engine: &'a Engine, a: &Admin, request: &Request) -> DataService<'a> {
    DataService {
        engine,
        principal: admin_principal(a),
        ip: Some(request.ip().to_string()),
        locale: None,
        depth: 0,
    }
}

fn parse<T: serde::de::DeserializeOwned>(request: &Request) -> laravel::Result<T> {
    let raw: Value = request.json()?;
    serde_json::from_value(raw).map_err(|e| laravel::abort_with(422, e.to_string()))
}

/// The user collections the admin may read, with their definitions.
async fn readable(svc: &DataService<'_>) -> laravel::Result<BTreeMap<String, majan_core::schema::Collection>> {
    let (catalog, grants) = svc.grants().await?;
    Ok(catalog
        .into_iter()
        .filter(|(name, _)| !is_system_collection(name) && grants.get(name).is_some_and(|g| g.read.is_some()))
        .collect())
}

#[laravel::query]
pub struct ListParams {
    collection: Option<String>,
}

/// `GET /admin/bookmarks[?collection=c]`: the views the admin sees, of the
/// collections they may read, fitted to the current data model.
pub async fn index(
    Authenticated(admin): Authenticated<Admin>,
    engine: Inject<Engine>,
    Query(params): Query<ListParams>,
    request: Request,
) -> laravel::Result<Json<Value>> {
    let v = viewer(&admin);
    let collections = readable(&data(&engine, &admin, &request)).await?;
    let rows = bookmarks::visible(&engine, &v, params.collection.as_deref()).await?;
    let list: Vec<Value> = rows
        .into_iter()
        .filter_map(|mut b| {
            let c = collections.get(&b.collection)?;
            bookmark::reconcile(c, &mut b.view);
            Some(b.to_json(&v))
        })
        .collect();
    Ok(Json(json!({ "data": list })))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct NewBookmark {
    collection: String,
    name: String,
    #[serde(default = "personal")]
    scope: Scope,
    #[serde(default)]
    role: Option<String>,
    #[serde(default)]
    view: View,
}

fn personal() -> Scope {
    Scope::Personal
}

/// `POST /admin/bookmarks`
pub async fn store(
    Authenticated(admin): Authenticated<Admin>,
    engine: Inject<Engine>,
    request: Request,
) -> laravel::Result<Json<Value>> {
    let v = viewer(&admin);
    let input: NewBookmark = parse(&request)?;
    let collections = readable(&data(&engine, &admin, &request)).await?;
    let c = collections
        .get(&input.collection)
        .ok_or_else(|| laravel::abort_with(404, "unknown collection"))?;
    let owner = bookmark::owner_for(&v, input.scope, input.role).map_err(error::core)?;
    if let Some(role) = &owner.role {
        let roles = crate::services::access::load_roles(&engine, "panel").await?;
        if !roles.contains_key(role) {
            return Err(laravel::abort_with(422, format!("unknown panel role `{role}`")));
        }
    }
    bookmark::check(c, &input.name, &input.view).map_err(error::core)?;
    let id = bookmarks::create(&engine, &owner, &input.collection, &input.name, &input.view).await?;
    Ok(Json(json!({ "data": written(&engine, &v, id).await? })))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Changes {
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    view: Option<View>,
}

/// Loads a view the admin may change, or says why not.
async fn managed(engine: &Engine, admin: &Admin, id: i64) -> laravel::Result<(Viewer, bookmarks::Stored)> {
    let v = viewer(admin);
    match bookmarks::by_id(engine, id).await? {
        Some(b) if bookmark::may_manage(&b.owner, &v) => Ok((v, b)),
        Some(b) if bookmark::visible(&b.owner, &v) => Err(laravel::abort_with(
            403,
            "only its owner or a platform admin can change this view",
        )),
        // Someone else's personal view does not exist for the caller.
        _ => Err(not_found()),
    }
}

fn not_found() -> laravel::Error {
    laravel::abort_with(404, "view not found")
}

/// The stored view as the caller gets it back after a write.
async fn written(engine: &Engine, v: &Viewer, id: i64) -> laravel::Result<Value> {
    Ok(bookmarks::by_id(engine, id).await?.ok_or_else(not_found)?.to_json(v))
}

/// `PATCH /admin/bookmarks/{id}` with `name` and/or `view`; the scope stays.
pub async fn update(
    Authenticated(admin): Authenticated<Admin>,
    engine: Inject<Engine>,
    Params(id): Params<i64>,
    request: Request,
) -> laravel::Result<Json<Value>> {
    let (v, b) = managed(&engine, &admin, id).await?;
    let changes: Changes = parse(&request)?;
    let collections = readable(&data(&engine, &admin, &request)).await?;
    let c = collections
        .get(&b.collection)
        .ok_or_else(|| laravel::abort_with(404, "unknown collection"))?;
    let name = changes.name.unwrap_or(b.name);
    let view = changes.view.unwrap_or(b.view);
    bookmark::check(c, &name, &view).map_err(error::core)?;
    bookmarks::update(&engine, id, &name, &view).await?;
    Ok(Json(json!({ "data": written(&engine, &v, id).await? })))
}

/// `DELETE /admin/bookmarks/{id}`
pub async fn destroy(
    Authenticated(admin): Authenticated<Admin>,
    engine: Inject<Engine>,
    Params(id): Params<i64>,
) -> laravel::Result<Json<Value>> {
    managed(&engine, &admin, id).await?;
    bookmarks::delete(&engine, id).await?;
    Ok(Json(json!({ "data": null })))
}
