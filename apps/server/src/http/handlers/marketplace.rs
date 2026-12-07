//! Plugin marketplace (platform super admins only; see `services::marketplace`).
//!
//! - `GET  /admin/marketplace?refresh=1`                 the verified index with install state
//! - `GET  /admin/marketplace/{id}/{version}`            what an install would add
//! - `POST /admin/marketplace/{id}/{version}/install`    `{sha256}`: installs the reviewed release
use laravel::prelude::*;
use serde_json::{Value, json};

use super::access::require_platform;
use crate::models::Admin;
use crate::services::engine::Engine;
use crate::services::marketplace::{self as svc, Error};
use crate::services::plugins;

/// Coded refusals answer `{message, code}`; other errors go the usual way.
fn respond(r: Result<Value, Error>) -> laravel::Result<Response> {
    match r {
        Ok(v) => Ok(Json(v).into_response()),
        Err(Error::Coded(f)) => {
            let status = StatusCode::from_u16(f.status).unwrap_or(StatusCode::BAD_GATEWAY);
            Ok((status, Json(f.body())).into_response())
        }
        Err(Error::Other(e)) => Err(e),
    }
}

#[laravel::query]
pub struct ListParams {
    refresh: Option<String>,
}

pub async fn index(
    Authenticated(admin): Authenticated<Admin>,
    engine: Inject<Engine>,
    Query(q): Query<ListParams>,
) -> laravel::Result<Response> {
    require_platform(&admin)?;
    let refresh = q.refresh.is_some_and(|v| v == "1" || v == "true");
    respond(svc::list(&engine, refresh).await)
}

pub async fn show(
    Authenticated(admin): Authenticated<Admin>,
    engine: Inject<Engine>,
    Params((id, version)): Params<(String, String)>,
) -> laravel::Result<Response> {
    require_platform(&admin)?;
    respond(svc::details(&engine, &id, &version).await)
}

pub async fn install(
    Authenticated(admin): Authenticated<Admin>,
    engine: Inject<Engine>,
    Params((id, version)): Params<(String, String)>,
    request: Request,
) -> laravel::Result<Response> {
    require_platform(&admin)?;
    // The sha256 the admin reviewed in the details dialog; required here.
    let body: Value = request.json().unwrap_or(Value::Null);
    let Some(sha) = body.get("sha256").and_then(Value::as_str) else {
        return respond(Err(svc::Failure::invalid(
            "`sha256` of the reviewed version is required",
        )
        .into()));
    };
    let ip = Some(request.ip().to_string());
    let actor = format!("admin:{}", admin.id);
    let result = match svc::install(&engine, &id, Some(&version), Some(sha), &actor, ip).await {
        Ok(done) => match plugins::load(&engine, &done.id).await? {
            Some(p) => Ok(json!({ "data": p.to_json() })),
            None => return Err(laravel::abort_with(404, "unknown plugin")),
        },
        Err(e) => Err(e),
    };
    respond(result)
}
