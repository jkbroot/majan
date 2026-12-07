//! File library endpoints. Panel: full library. App users: a file's URL when
//! their policies allow reading `majan_files`.
use majan_core::query::ReadQuery;
use laravel::http::UploadedFile;
use laravel::prelude::*;
use serde_json::{Value, json};

use majan_core::permission::Action;

use crate::http::handlers::items::{admin_principal, user_principal};
use crate::models::{Admin, User};
use crate::services::data::DataService;
use crate::services::engine::Engine;
use crate::services::files::{self, ListOptions};

#[laravel::input]
#[validate(anyone)]
pub struct Upload {
    #[validate(required)]
    file: UploadedFile,
    folder: Option<String>,
}

#[laravel::query]
pub struct ListParams {
    search: Option<String>,
    folder: Option<String>,
    kind: Option<String>,
    limit: Option<i64>,
    offset: Option<i64>,
}

/// The panel user's data service; files follow their policies on `majan_files`.
/// Without the client address, IP-bound policies do not apply (deny).
fn admin_svc<'a>(engine: &'a Engine, admin: &Admin, request: Option<&Request>) -> DataService<'a> {
    let ip = request.map(|r| r.ip().to_string());
    DataService { engine, principal: admin_principal(admin), ip, locale: None, depth: 0 }
}

async fn require(svc: &DataService<'_>, action: Action) -> laravel::Result<()> {
    if !svc.allows(majan_core::schema::FILES, action).await? {
        laravel::abort!(403);
    }
    Ok(())
}

pub async fn index(
    Authenticated(admin): Authenticated<Admin>,
    engine: Inject<Engine>,
    Query(p): Query<ListParams>,
    request: Request,
) -> laravel::Result<Json<Value>> {
    let svc = admin_svc(&engine, &admin, Some(&request));
    require(&svc, Action::Read).await?;
    let opts = ListOptions {
        search: p.search.filter(|s| !s.trim().is_empty()),
        folder: p.folder.filter(|s| !s.is_empty()),
        kind: p.kind.filter(|s| !s.is_empty()),
        limit: p.limit.unwrap_or(48).clamp(1, 200),
        offset: p.offset.unwrap_or(0).max(0),
    };
    let (rows, total) = files::list(&engine, &opts).await?;
    // Row filters in the caller's policies hide files from the list too.
    let ids: Vec<i64> = rows.iter().map(|r| r.id).collect();
    let readable = svc.readable_ids(majan_core::schema::FILES, &ids).await?;
    let mut data = Vec::with_capacity(rows.len());
    for row in rows.into_iter().filter(|r| readable.contains(&r.id)) {
        data.push(files::with_url(row).await?);
    }
    Ok(Json(json!({ "data": data, "meta": { "total": total } })))
}

pub async fn store(
    Authenticated(admin): Authenticated<Admin>,
    engine: Inject<Engine>,
    Valid(form): Valid<Upload>,
) -> laravel::Result<(StatusCode, Json<Value>)> {
    require(&admin_svc(&engine, &admin, None), Action::Create).await?;
    let folder = form.folder.unwrap_or_default();
    let row = files::upload(&engine, &form.file, &folder, &format!("admin:{}", admin.id)).await?;
    Ok((StatusCode::CREATED, Json(json!({ "data": files::with_url(row).await? }))))
}

pub async fn show(
    Authenticated(admin): Authenticated<Admin>,
    engine: Inject<Engine>,
    Params(id): Params<i64>,
    request: Request,
) -> laravel::Result<Json<Value>> {
    admin_svc(&engine, &admin, Some(&request)).get(majan_core::schema::FILES, id, &ReadQuery::default()).await?;
    let row = files::find(&engine, id).await?.or_abort(404)?;
    Ok(Json(json!({ "data": files::with_url(row).await? })))
}

pub async fn update(
    Authenticated(admin): Authenticated<Admin>,
    engine: Inject<Engine>,
    Params(id): Params<i64>,
    request: Request,
) -> laravel::Result<Json<Value>> {
    let svc = admin_svc(&engine, &admin, Some(&request));
    require(&svc, Action::Update).await?;
    svc.get(majan_core::schema::FILES, id, &ReadQuery::default()).await?;
    let raw: Value = request.json()?;
    let body: files::Change = serde_json::from_value(raw).map_err(|e| laravel::abort_with(422, e.to_string()))?;
    let mut fields = Vec::new();
    if body.original_name.is_some() {
        fields.push("original_name");
    }
    if body.focal.is_some() {
        fields.extend(["focal_x", "focal_y"]);
    }
    svc.require_update(majan_core::schema::FILES, id, &fields).await?;
    let row = files::update(&engine, id, &body).await?.or_abort(404)?;
    Ok(Json(json!({ "data": files::with_url(row).await? })))
}

#[laravel::input]
#[validate(anyone)]
pub struct Replacement {
    #[validate(required)]
    file: UploadedFile,
}

/// `POST /admin/files/{id}/replace`: new content, same file id.
pub async fn replace(
    Authenticated(admin): Authenticated<Admin>,
    engine: Inject<Engine>,
    Params(id): Params<i64>,
    Valid(form): Valid<Replacement>,
) -> laravel::Result<Json<Value>> {
    let svc = admin_svc(&engine, &admin, None);
    require(&svc, Action::Update).await?;
    svc.get(majan_core::schema::FILES, id, &ReadQuery::default()).await?;
    // New content changes the stored object, type and size: a whole-row update.
    let whole = [
        "key",
        "disk",
        "content_type",
        "size",
        "visibility",
        "original_name",
        "focal_x",
        "focal_y",
    ];
    svc.require_update(majan_core::schema::FILES, id, &whole).await?;
    let old = files::find(&engine, id).await?.or_abort(404)?;
    let row = files::replace(&engine, &old, &form.file).await?;
    Ok(Json(json!({ "data": files::with_url(row).await? })))
}

pub async fn destroy(Authenticated(admin): Authenticated<Admin>, engine: Inject<Engine>, Params(id): Params<i64>) -> laravel::Result<StatusCode> {
    if !admin.super_admin {
        laravel::abort!(403);
    }
    let row = files::find(&engine, id).await?.or_abort(404)?;
    files::delete(&engine, &row).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// `GET /files/{id}` for app users: checked against their policies on `majan_files`.
pub async fn app_show(
    Authenticated(user): Authenticated<User>,
    engine: Inject<Engine>,
    Params(id): Params<i64>,
    request: Request,
) -> laravel::Result<Json<Value>> {
    let svc = DataService { engine: &engine, principal: user_principal(&user), ip: Some(request.ip().to_string()), locale: None, depth: 0 };
    svc.get(majan_core::schema::FILES, id, &ReadQuery::default()).await?;
    let row = files::find(&engine, id).await?.or_abort(404)?;
    Ok(Json(json!({ "data": files::with_url(row).await? })))
}
