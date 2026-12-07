//! OAuth 2.1 for the MCP server (see `services::mcp_oauth`).
//!
//! - `GET  /.well-known/oauth-protected-resource[/api/v1/mcp]`  RFC 9728
//! - `GET  /.well-known/oauth-authorization-server`              RFC 8414
//! - `POST /api/v1/mcp/oauth/register`   dynamic client registration
//! - `GET  /api/v1/mcp/oauth/authorize`  to the panel's consent page
//! - `POST /api/v1/mcp/oauth/token`      codes and refresh tokens (form-encoded)
//! - `POST /api/v1/mcp/oauth/revoke`     RFC 7009
//! - `/api/v1/admin/mcp/...`             consent and connected apps (panel)
use std::collections::HashMap;

use laravel::container::Inject;
use laravel::http::Redirect;
use laravel::prelude::*;
use serde_json::{Value, json};

use crate::models::Admin;
use crate::services::engine::Engine;
use crate::services::mcp_oauth::{self as svc, Authorize, OAuthError};

fn form(bytes: &[u8]) -> HashMap<String, String> {
    let mut out = HashMap::new();
    for (k, v) in url::form_urlencoded::parse(bytes) {
        // A parameter sent twice is an error in OAuth; keep neither.
        if out.insert(k.to_string(), v.to_string()).is_some() {
            out.insert(k.to_string(), String::new());
        }
    }
    out
}

fn no_store(status: u16, body: Value) -> Response {
    let status = StatusCode::from_u16(status).unwrap_or(StatusCode::BAD_REQUEST);
    (
        status,
        [("cache-control", "no-store"), ("pragma", "no-cache")],
        Json(body),
    )
        .into_response()
}

fn oauth_error(e: OAuthError) -> Response {
    no_store(e.status, e.body())
}

pub async fn resource_metadata(engine: Inject<Engine>) -> laravel::Result<Json<Value>> {
    Ok(Json(svc::resource_metadata(&engine).await?))
}

pub async fn server_metadata(engine: Inject<Engine>) -> laravel::Result<Json<Value>> {
    Ok(Json(svc::server_metadata(&engine).await?))
}

pub async fn register(engine: Inject<Engine>, request: Request) -> laravel::Result<Response> {
    if !svc::enabled(&engine).await? {
        laravel::abort!(404);
    }
    let body = request.content().map(|b| b.to_vec()).unwrap_or_default();
    if body.len() > 16 * 1024 {
        return Ok(oauth_error(OAuthError {
            status: 400,
            error: "invalid_client_metadata",
            description: "too large".into(),
        }));
    }
    let doc: Value = match serde_json::from_slice(&body) {
        Ok(v) => v,
        Err(_) => {
            return Ok(oauth_error(OAuthError {
                status: 400,
                error: "invalid_client_metadata",
                description: "not JSON".into(),
            }));
        }
    };
    Ok(match svc::register(&engine, &doc).await {
        Ok(v) => no_store(201, v),
        Err(e) => oauth_error(e),
    })
}

pub async fn authorize(engine: Inject<Engine>, request: Request) -> laravel::Result<Response> {
    let q = form(request.uri().query().unwrap_or("").as_bytes());
    Ok(match svc::authorize(&engine, &q).await? {
        Authorize::Consent(url) | Authorize::ClientError(url) => Redirect::to(url).into_response(),
        Authorize::Refuse(message) => (
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": "invalid_request", "error_description": message })),
        )
            .into_response(),
    })
}

pub async fn token(engine: Inject<Engine>, request: Request) -> laravel::Result<Response> {
    let body = request.content().map(|b| b.to_vec()).unwrap_or_default();
    if body.len() > 8 * 1024 {
        return Ok(oauth_error(OAuthError {
            status: 400,
            error: "invalid_request",
            description: "too large".into(),
        }));
    }
    Ok(match svc::token(&engine, &form(&body)).await {
        Ok(v) => no_store(200, v),
        Err(e) => oauth_error(e),
    })
}

pub async fn revoke(engine: Inject<Engine>, request: Request) -> laravel::Result<StatusCode> {
    if !svc::enabled(&engine).await? {
        laravel::abort!(404);
    }
    let body = request.content().map(|b| b.to_vec()).unwrap_or_default();
    if body.len() <= 8 * 1024 {
        svc::revoke(&engine, &form(&body)).await?;
    }
    Ok(StatusCode::OK)
}

/// `GET /admin/mcp/consent/{id}`: what the consent page shows.
pub async fn consent(
    Authenticated(_admin): Authenticated<Admin>,
    engine: Inject<Engine>,
    Params(id): Params<String>,
) -> laravel::Result<Json<Value>> {
    Ok(Json(json!({ "data": svc::consent_info(&engine, &id).await? })))
}

#[derive(serde::Deserialize)]
struct Decision {
    approve: bool,
    #[serde(default)]
    allow_write: bool,
}

/// `POST /admin/mcp/consent/{id}`: approve or deny; answers where to go.
pub async fn decide(
    Authenticated(admin): Authenticated<Admin>,
    engine: Inject<Engine>,
    Params(id): Params<String>,
    request: Request,
) -> laravel::Result<Json<Value>> {
    let raw: Value = request.json()?;
    let d: Decision = serde_json::from_value(raw).map_err(|e| laravel::abort_with(422, e.to_string()))?;
    let ip = Some(request.ip().to_string());
    let to = svc::decide(&engine, &admin, &id, d.approve, d.allow_write, ip).await?;
    Ok(Json(json!({ "data": { "redirect": to } })))
}

/// `GET /admin/mcp/connections`
pub async fn connections(
    Authenticated(admin): Authenticated<Admin>,
    engine: Inject<Engine>,
) -> laravel::Result<Json<Value>> {
    let enabled = svc::enabled(&engine).await?;
    Ok(Json(
        json!({ "data": svc::connections(&engine, &admin).await?, "enabled": enabled }),
    ))
}

/// `DELETE /admin/mcp/connections/{id}`
pub async fn disconnect(
    Authenticated(admin): Authenticated<Admin>,
    engine: Inject<Engine>,
    Params(id): Params<i64>,
    request: Request,
) -> laravel::Result<StatusCode> {
    svc::disconnect(&engine, &admin, id, Some(request.ip().to_string())).await?;
    Ok(StatusCode::NO_CONTENT)
}
