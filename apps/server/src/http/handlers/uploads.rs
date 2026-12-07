//! Resumable uploads for the panel (tus 1.0.0: core, creation, termination).
//! Every request is authenticated and needs create access on `majan_files`;
//! an upload URL alone gives nothing.
use laravel::prelude::*;
use majan_core::permission::Action;
use majan_core::resumable;
use serde_json::json;

use crate::http::handlers::items::admin_principal;
use crate::models::Admin;
use crate::services::data::DataService;
use crate::services::engine::Engine;
use crate::services::{files, uploads};

fn owner(admin: &Admin) -> String {
    format!("admin:{}", admin.id)
}

async fn require_create(engine: &Engine, admin: &Admin, request: &Request) -> laravel::Result<()> {
    let svc = DataService {
        engine,
        principal: admin_principal(admin),
        ip: Some(request.ip().to_string()),
        locale: None,
        depth: 0,
    };
    if !svc.allows(majan_core::schema::FILES, Action::Create).await? {
        laravel::abort!(403);
    }
    Ok(())
}

fn version(request: &Request) -> laravel::Result<()> {
    resumable::check_version(request.header("tus-resumable")).map_err(|e| laravel::abort_with(412, e.to_string()))
}

fn size(request: &Request, name: &str) -> laravel::Result<u64> {
    resumable::parse_size(request.header(name), name).map_err(|e| laravel::abort_with(400, e.to_string()))
}

/// Adds the tus headers (and `extra`) to a response.
fn tus(mut response: Response, extra: Vec<(&'static str, String)>) -> Response {
    let headers = response.headers_mut();
    let base = [
        ("tus-resumable", resumable::TUS_VERSION.to_owned()),
        ("cache-control", "no-store".to_owned()),
    ];
    for (k, v) in base.into_iter().chain(extra) {
        if let Ok(v) = axum::http::HeaderValue::from_str(&v) {
            headers.insert(axum::http::HeaderName::from_static(k), v);
        }
    }
    response
}

/// `POST /admin/uploads` with `Upload-Length` and optional `Upload-Metadata`.
pub async fn create(
    Authenticated(admin): Authenticated<Admin>,
    engine: Inject<Engine>,
    request: Request,
) -> laravel::Result<Response> {
    version(&request)?;
    if request.header("upload-defer-length").is_some() {
        laravel::abort!(400, "Upload-Length is required");
    }
    let length = size(&request, "Upload-Length")?;
    let meta = resumable::parse_metadata(request.header("upload-metadata"))
        .map_err(|e| laravel::abort_with(400, e.to_string()))?;
    require_create(&engine, &admin, &request).await?;
    let id = uploads::create(&engine, &owner(&admin), length, &meta).await?;
    let response = (StatusCode::CREATED, Json(json!({ "data": { "id": id } }))).into_response();
    Ok(tus(
        response,
        vec![
            ("location", format!("/api/v1/admin/uploads/{id}")),
            ("upload-offset", "0".to_owned()),
            (
                "access-control-expose-headers",
                "Location, Upload-Offset, Tus-Resumable, X-Majan-File-Id".to_owned(),
            ),
        ],
    ))
}

/// `GET` (and `HEAD`) `/admin/uploads/{id}`: how far the upload got, and the
/// file once it is complete.
pub async fn show(
    Authenticated(admin): Authenticated<Admin>,
    engine: Inject<Engine>,
    Params(id): Params<String>,
) -> laravel::Result<Response> {
    let up = uploads::find(&engine, &id, &owner(&admin)).await?.or_abort(404)?;
    let mut extra = vec![
        ("upload-offset", up.received.to_string()),
        ("upload-length", up.length.to_string()),
        (
            "access-control-expose-headers",
            "Upload-Offset, Upload-Length, Tus-Resumable, X-Majan-File-Id".to_owned(),
        ),
    ];
    let file = match up.file_id {
        Some(fid) => {
            extra.push(("x-majan-file-id", fid.to_string()));
            match files::find(&engine, fid).await? {
                Some(row) => Some(files::with_url(row).await?),
                None => None,
            }
        }
        None => None,
    };
    let body = json!({ "data": { "id": up.id, "offset": up.received, "length": up.length, "file": file } });
    Ok(tus((StatusCode::OK, Json(body)).into_response(), extra))
}

/// `PATCH /admin/uploads/{id}`: one chunk at `Upload-Offset`.
pub async fn patch(
    Authenticated(admin): Authenticated<Admin>,
    engine: Inject<Engine>,
    Params(id): Params<String>,
    request: Request,
) -> laravel::Result<Response> {
    version(&request)?;
    let content_type = request.header("content-type").unwrap_or_default();
    if content_type.split(';').next().map(str::trim) != Some(resumable::PATCH_CONTENT_TYPE) {
        laravel::abort!(415, "Content-Type must be application/offset+octet-stream");
    }
    let offset = size(&request, "Upload-Offset")?;
    // Checked on every chunk, so access lost mid-upload stops it.
    require_create(&engine, &admin, &request).await?;
    let up = uploads::find(&engine, &id, &owner(&admin)).await?.or_abort(404)?;
    let body = request.into_http().into_body();
    let expose = (
        "access-control-expose-headers",
        "Upload-Offset, Tus-Resumable, X-Majan-File-Id".to_owned(),
    );
    match uploads::append(&engine, &up, offset, body).await? {
        uploads::Appended::Partial(now) => Ok(tus(
            StatusCode::NO_CONTENT.into_response(),
            vec![("upload-offset", now.to_string()), expose],
        )),
        uploads::Appended::Done(file_id) => Ok(tus(
            StatusCode::NO_CONTENT.into_response(),
            vec![
                ("upload-offset", up.length.to_string()),
                ("x-majan-file-id", file_id.to_string()),
                expose,
            ],
        )),
    }
}

/// `DELETE /admin/uploads/{id}`: cancels an unfinished upload.
pub async fn destroy(
    Authenticated(admin): Authenticated<Admin>,
    engine: Inject<Engine>,
    Params(id): Params<String>,
    request: Request,
) -> laravel::Result<Response> {
    version(&request)?;
    let up = uploads::find(&engine, &id, &owner(&admin)).await?.or_abort(404)?;
    if up.file_id.is_some() {
        laravel::abort!(409, "this upload is already complete");
    }
    uploads::cancel(&engine, &up).await?;
    Ok(tus(StatusCode::NO_CONTENT.into_response(), vec![]))
}
