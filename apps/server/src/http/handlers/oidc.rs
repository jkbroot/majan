//! Majan as an OpenID Connect provider (see `services::oidc`).
//!
//! - `GET  /.well-known/openid-configuration`  discovery
//! - `GET  /api/v1/oidc/authorize`             to the app panel's consent page
//! - `POST /api/v1/oidc/token`                 codes for tokens (form-encoded)
//! - `GET|POST /api/v1/oidc/userinfo`          claims for an access token
//! - `GET  /api/v1/oidc/jwks`                  the signing key
//! - `/api/v1/oidc/requests/{id}`              consent (app users)
//! - `/api/v1/admin/oidc/clients`              registered apps (platform)
use std::collections::HashMap;

use base64::Engine as _;
use laravel::container::Inject;
use laravel::http::Redirect;
use laravel::prelude::*;
use serde_json::{Value, json};

use super::access::require_platform;
use crate::models::{Admin, User};
use crate::services::engine::Engine;
use crate::services::mcp_oauth::OAuthError;
use crate::services::oidc::{self as svc, Authorize};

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

fn cached(body: Value) -> Response {
    ([("cache-control", "public, max-age=300")], Json(body)).into_response()
}

/// HTTP Basic client credentials (RFC 6749 2.3.1: form-encoded, then base64).
fn basic(request: &Request) -> Option<(String, String)> {
    let raw = request.header("authorization")?.strip_prefix("Basic ")?;
    let decoded = base64::engine::general_purpose::STANDARD.decode(raw.trim()).ok()?;
    let text = String::from_utf8(decoded).ok()?;
    let (id, secret) = text.split_once(':')?;
    let dec = |s: &str| {
        url::form_urlencoded::parse(format!("x={s}").as_bytes())
            .next()
            .map(|(_, v)| v.to_string())
    };
    Some((dec(id)?, dec(secret)?))
}

pub async fn discovery(engine: Inject<Engine>) -> laravel::Result<Response> {
    Ok(cached(svc::discovery(&engine).await?))
}

pub async fn jwks(engine: Inject<Engine>) -> laravel::Result<Response> {
    Ok(cached(svc::jwks(&engine).await?))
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
        return Ok(no_store(
            400,
            OAuthError::new(400, "invalid_request", "too large").body(),
        ));
    }
    Ok(match svc::token(&engine, &form(&body), basic(&request)).await {
        Ok(v) => no_store(200, v),
        Err(e) => {
            let mut r = no_store(e.status, e.body());
            if e.status == 401 {
                r = r.with_header("www-authenticate", "Basic realm=\"majan\"");
            }
            r
        }
    })
}

pub async fn userinfo(engine: Inject<Engine>, request: Request) -> laravel::Result<Response> {
    let bearer = request
        .header("authorization")
        .and_then(|h| h.strip_prefix("Bearer "))
        .map(str::trim);
    Ok(match svc::userinfo(&engine, bearer).await? {
        Some(claims) => no_store(200, claims),
        None => no_store(401, json!({ "error": "invalid_token" }))
            .with_header("www-authenticate", "Bearer error=\"invalid_token\""),
    })
}

/// `GET /oidc/requests/{id}`: what the consent page shows (no sign-in needed).
pub async fn request_info(engine: Inject<Engine>, Params(id): Params<String>) -> laravel::Result<Json<Value>> {
    Ok(Json(json!({ "data": svc::consent_info(&engine, &id).await? })))
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Decision {
    approve: bool,
}

/// `POST /oidc/requests/{id}` `{approve}` (signed-in app user).
pub async fn decide(
    Authenticated(user): Authenticated<User>,
    engine: Inject<Engine>,
    Params(id): Params<String>,
    request: Request,
) -> laravel::Result<Json<Value>> {
    let raw: Value = request.json()?;
    let d: Decision = serde_json::from_value(raw).map_err(|e| laravel::abort_with(422, e.to_string()))?;
    let to = svc::decide(&engine, &user, &id, d.approve, Some(request.ip().to_string())).await?;
    Ok(Json(json!({ "data": { "redirect": to } })))
}

/// `GET /admin/oidc/clients`
pub async fn clients(
    Authenticated(admin): Authenticated<Admin>,
    engine: Inject<Engine>,
) -> laravel::Result<Json<Value>> {
    require_platform(&admin)?;
    Ok(Json(json!({
        "data": svc::clients(&engine).await?,
        "enabled": svc::enabled(&engine).await?,
        "issuer": svc::issuer(),
    })))
}

/// `POST /admin/oidc/clients` `{name, redirect_uris, confidential?, trusted?, tenant?}`
pub async fn create_client(
    Authenticated(admin): Authenticated<Admin>,
    engine: Inject<Engine>,
    request: Request,
) -> laravel::Result<(StatusCode, Json<Value>)> {
    require_platform(&admin)?;
    let raw: Value = request.json()?;
    let c: svc::NewClient = serde_json::from_value(raw).map_err(|e| laravel::abort_with(422, e.to_string()))?;
    let out = svc::create_client(&engine, &admin, c, Some(request.ip().to_string())).await?;
    Ok((StatusCode::CREATED, Json(json!({ "data": out }))))
}

/// `DELETE /admin/oidc/clients/{id}`
pub async fn delete_client(
    Authenticated(admin): Authenticated<Admin>,
    engine: Inject<Engine>,
    Params(id): Params<i64>,
    request: Request,
) -> laravel::Result<StatusCode> {
    require_platform(&admin)?;
    svc::delete_client(&engine, &admin, id, Some(request.ip().to_string())).await?;
    Ok(StatusCode::NO_CONTENT)
}
