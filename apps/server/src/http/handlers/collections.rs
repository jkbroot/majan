//! Data-model editing (panel, super admins only for changes).
//!
//! Every change is planned by `majan_core::ddl::Planner` (pure, tested) and
//! applied by the engine in one transaction, so a failed edit leaves no trace.
use std::collections::BTreeMap;

use majan_core::ddl::{Catalog, CollectionPatch, FieldPatch, Planner, SchemaPlan};
use majan_core::ports::SchemaRepository;
use majan_core::schema::{Collection, Field};
use laravel::prelude::*;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};

use crate::http::error;
use crate::models::Admin;
use crate::services::engine::{EditError, Engine};
use crate::services::profile;

/// The data model: super admins only.
fn require_platform(admin: &Admin) -> laravel::Result<()> {
    super::access::require_platform(admin)
}

fn parse<T: DeserializeOwned>(request: &Request) -> laravel::Result<T> {
    let raw: Value = request.json()?;
    serde_json::from_value(raw).map_err(|e| laravel::abort_with(422, e.to_string()))
}

async fn catalog(engine: &Engine) -> laravel::Result<Catalog> {
    Ok(engine
        .list()
        .await
        .map_err(error::port)?
        .into_iter()
        .map(|c| (c.name.to_string(), c))
        .chain(std::iter::once((
            majan_core::schema::FILES.to_owned(),
            majan_core::schema::files_collection(),
        )))
        .collect::<BTreeMap<_, _>>())
}

/// Plans with the current catalog, applies, and returns the updated collection.
/// The engine holds the schema lock from reading the catalog to commit, so
/// concurrent edits run one after the other instead of overwriting each other.
async fn run(
    engine: &Engine,
    name: &str,
    plan: impl FnOnce(&Planner<'_>) -> majan_core::CoreResult<SchemaPlan>,
) -> laravel::Result<Json<Value>> {
    let locales = crate::services::settings::effective(engine).await?.locales;
    let plan = engine
        .edit(|cat| {
            let plan = plan(&Planner::new(&engine.dialect, cat))?;
            majan_core::settings::translations_fit(&locales, &plan.upsert)?;
            Ok(plan)
        })
        .await
        .map_err(|e| match e {
            EditError::Plan(e) => error::core(e),
            // DDL failures (e.g. NOT NULL on a column that has empty rows) are the editor's to fix.
            EditError::Apply(e) => laravel::abort_with(422, e.to_string()),
        })?;
    let updated = plan.upsert.iter().find(|c| c.name.as_str() == name).cloned();
    crate::services::realtime::publish(crate::services::realtime::Event::Schema {
        collection: Some(name.to_owned()),
    })
    .await;
    Ok(Json(json!({ "data": updated })))
}

/// `GET /admin/openapi.json`: the application API, generated from the live data model.
pub async fn openapi(Authenticated(admin): Authenticated<Admin>, engine: Inject<Engine>) -> laravel::Result<Json<Value>> {
    // The whole model and every custom endpoint: platform only.
    require_platform(&admin)?;
    let cat = catalog(&engine).await?;
    let p = profile::load()?;
    let mut spec = majan_core::openapi::build(&cat, &p.project_name, env!("CARGO_PKG_VERSION"));
    majan_core::openapi::add_endpoints(&mut spec, &crate::services::endpoints::load_all(&engine).await?);
    Ok(Json(spec))
}

/// The field interface catalog the panel builds its editors from.
pub async fn interfaces(_: Authenticated<Admin>) -> Json<Value> {
    Json(json!({ "data": majan_core::interfaces::catalog_json() }))
}

/// Names of the collections a panel account may see the definition of:
/// `None` (all) for platform admins, else the ones its policies let it read,
/// so staff accounts never learn the rest of the model.
pub(crate) async fn visible_to(engine: &Engine, admin: &Admin, request: &Request) -> laravel::Result<Option<Vec<String>>> {
    if require_platform(admin).is_ok() {
        return Ok(None);
    }
    let svc = crate::services::data::DataService {
        engine,
        principal: crate::http::handlers::items::admin_principal(admin),
        ip: Some(request.ip().to_string()),
        locale: None,
        depth: 0,
    };
    let (catalog, grants) = svc.grants().await?;
    Ok(Some(
        catalog
            .into_keys()
            // System collections (files) have a fixed, public shape.
            .filter(|n| majan_core::schema::is_system_collection(n) || grants.get(n).is_some_and(|g| g.read.is_some()))
            .collect(),
    ))
}

pub async fn index(
    Authenticated(admin): Authenticated<Admin>,
    engine: Inject<Engine>,
    request: Request,
) -> laravel::Result<Json<Value>> {
    let mut list = engine.list().await.map_err(error::port)?;
    if let Some(names) = visible_to(&engine, &admin, &request).await? {
        list.retain(|c| names.iter().any(|n| n.as_str() == c.name.as_str()));
    }
    for c in list.iter_mut() {
        c.fields.sort_by_key(|f| f.meta.sort);
    }
    Ok(Json(json!({ "data": list })))
}

/// `GET /admin/content/folders`: the content sidebar's folders, cut to the
/// collections the caller may see. Super admins also get empty folders.
pub async fn folders(
    Authenticated(admin): Authenticated<Admin>,
    engine: Inject<Engine>,
    request: Request,
) -> laravel::Result<Json<Value>> {
    let stored = crate::services::settings::stored(&engine).await?;
    let all = stored.content_folders.clone().unwrap_or_default();
    let names: Vec<String> = match visible_to(&engine, &admin, &request).await? {
        Some(names) => names,
        None => engine.list().await.map_err(error::port)?.into_iter().map(|c| c.name.to_string()).collect(),
    };
    let platform = require_platform(&admin).is_ok();
    let list = majan_core::nav::for_viewer(&all, |c| names.iter().any(|n| n == c), platform);
    Ok(Json(json!({ "data": list })))
}

/// `PUT /admin/content/folders` `{data: [...]}`: replaces the folders. Super admins only.
pub async fn save_folders(
    Authenticated(admin): Authenticated<Admin>,
    engine: Inject<Engine>,
    request: Request,
) -> laravel::Result<Json<Value>> {
    require_platform(&admin)?;
    #[derive(serde::Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Body {
        data: Vec<majan_core::nav::Folder>,
    }
    let body: Body = serde_json::from_value(request.json()?).map_err(|e| laravel::abort_with(422, e.to_string()))?;
    let s = crate::services::settings::set_folders(&engine, body.data, admin.id).await?;
    let entry = majan_core::ports::AuditEntry {
        actor: format!("admin:{}", admin.id),
        action: "update".into(),
        collection: "majan_settings".into(),
        item: None,
        ip: Some(request.ip().to_string()),
        payload: Some(json!({ "content_folders": s.content_folders })),
    };
    if let Err(e) = majan_core::ports::AuditLog::record(&*engine, entry).await {
        tracing::error!(error = %e, "audit log write failed");
    }
    Ok(Json(json!({ "data": s.content_folders.unwrap_or_default() })))
}

pub async fn show(
    Authenticated(admin): Authenticated<Admin>,
    engine: Inject<Engine>,
    Params(name): Params<String>,
    request: Request,
) -> laravel::Result<Json<Value>> {
    if visible_to(&engine, &admin, &request).await?.is_some_and(|names| !names.contains(&name)) {
        laravel::abort!(404, "unknown collection");
    }
    let mut c = engine
        .find(&name)
        .await
        .map_err(error::port)?
        .ok_or_else(|| laravel::abort_with(404, "unknown collection"))?;
    c.fields.sort_by_key(|f| f.meta.sort);
    Ok(Json(json!({ "data": c })))
}

pub async fn store(
    Authenticated(admin): Authenticated<Admin>,
    engine: Inject<Engine>,
    request: Request,
) -> laravel::Result<(StatusCode, Json<Value>)> {
    require_platform(&admin)?;
    let collection: Collection = parse(&request)?;
    let name = collection.name.to_string();
    let out = run(&engine, &name, |p| p.create_collection(collection)).await?;
    Ok((StatusCode::CREATED, out))
}

pub async fn update(
    Authenticated(admin): Authenticated<Admin>,
    engine: Inject<Engine>,
    Params(name): Params<String>,
    request: Request,
) -> laravel::Result<Json<Value>> {
    require_platform(&admin)?;
    let patch: CollectionPatch = parse(&request)?;
    run(&engine, &name, |p| p.update_collection(&name, patch)).await
}

pub async fn destroy(
    Authenticated(admin): Authenticated<Admin>,
    engine: Inject<Engine>,
    Params(name): Params<String>,
) -> laravel::Result<StatusCode> {
    require_platform(&admin)?;
    let _ = run(&engine, &name, |p| p.delete_collection(&name)).await?;
    Ok(StatusCode::NO_CONTENT)
}

pub async fn add_field(
    Authenticated(admin): Authenticated<Admin>,
    engine: Inject<Engine>,
    Params(name): Params<String>,
    request: Request,
) -> laravel::Result<(StatusCode, Json<Value>)> {
    require_platform(&admin)?;
    let field: Field = parse(&request)?;
    Ok((
        StatusCode::CREATED,
        run(&engine, &name, |p| p.add_field(&name, field)).await?,
    ))
}

pub async fn update_field(
    Authenticated(admin): Authenticated<Admin>,
    engine: Inject<Engine>,
    Params((name, field)): Params<(String, String)>,
    request: Request,
) -> laravel::Result<Json<Value>> {
    require_platform(&admin)?;
    let patch: FieldPatch = parse(&request)?;
    run(&engine, &name, |p| p.update_field(&name, &field, patch)).await
}

#[derive(serde::Deserialize)]
struct Rename {
    to: String,
}

pub async fn rename_field(
    Authenticated(admin): Authenticated<Admin>,
    engine: Inject<Engine>,
    Params((name, field)): Params<(String, String)>,
    request: Request,
) -> laravel::Result<Json<Value>> {
    require_platform(&admin)?;
    let body: Rename = parse(&request)?;
    run(&engine, &name, |p| p.rename_field(&name, &field, &body.to)).await
}

pub async fn delete_field(
    Authenticated(admin): Authenticated<Admin>,
    engine: Inject<Engine>,
    Params((name, field)): Params<(String, String)>,
) -> laravel::Result<Json<Value>> {
    require_platform(&admin)?;
    run(&engine, &name, |p| p.delete_field(&name, &field)).await
}

#[derive(serde::Deserialize)]
struct Order {
    order: Vec<String>,
}

pub async fn reorder_fields(
    Authenticated(admin): Authenticated<Admin>,
    engine: Inject<Engine>,
    Params(name): Params<String>,
    request: Request,
) -> laravel::Result<Json<Value>> {
    require_platform(&admin)?;
    let body: Order = parse(&request)?;
    run(&engine, &name, |p| p.reorder_fields(&name, &body.order)).await
}
