//! `POST /mcp`: the MCP server (Streamable HTTP, JSON answers, no sessions).
//! Authenticated by an API key with MCP turned on (`X-Api-Key` or
//! `Authorization: Bearer`), or by an OAuth access token from this server's
//! own authorization server (`services::mcp_oauth`).
use laravel::container::Inject;
use laravel::prelude::*;
use serde_json::Value;

use crate::services::engine::Engine;
use crate::services::{endpoints, mcp, mcp_oauth};

/// `WWW-Authenticate` for OAuth clients (RFC 9728 discovery, RFC 6750 errors).
fn challenge(error: Option<&str>) -> Option<String> {
    let base = mcp_oauth::app_url()?;
    let mut v = format!(
        "Bearer resource_metadata=\"{}\", scope=\"{}\"",
        mcp_oauth::resource_metadata_url(&base),
        majan_core::mcp_oauth::SCOPES.join(" ")
    );
    if let Some(e) = error {
        v.push_str(&format!(", error=\"{e}\""));
    }
    Some(v)
}

fn with_challenge(status: StatusCode, body: Value, header: Option<String>) -> Response {
    match header {
        Some(h) => (status, [("www-authenticate", h)], Json(body)).into_response(),
        None => (status, Json(body)).into_response(),
    }
}

fn rpc_error(status: StatusCode, message: &str) -> Response {
    (
        status,
        Json(majan_core::mcp::error(
            Value::Null,
            majan_core::mcp::INVALID_REQUEST,
            message,
        )),
    )
        .into_response()
}

pub async fn post(engine: Inject<Engine>, request: Request) -> laravel::Result<Response> {
    if !mcp::origin_allowed(request.header("origin")) {
        return Ok(rpc_error(StatusCode::FORBIDDEN, "origin not allowed"));
    }
    if !majan_core::mcp::header_version_ok(request.header("mcp-protocol-version")) {
        return Ok(rpc_error(StatusCode::BAD_REQUEST, "unsupported MCP-Protocol-Version"));
    }
    let api_key = request.header("x-api-key").map(str::trim).filter(|k| !k.is_empty()).map(str::to_owned);
    let bearer = request.bearer_token().map(|t| t.trim().to_owned()).filter(|t| !t.is_empty());
    let oauth_on = mcp_oauth::enabled(&engine).await?;
    let ip = request.ip().to_string();
    let found = match (&api_key, &bearer) {
        (None, Some(t)) if t.starts_with(mcp_oauth::ACCESS_PREFIX) => mcp_oauth::principal(&engine, t, &ip)
            .await?
            .map(|(p, read_only)| (p, mcp::Mode { read_only, oauth: true })),
        (key, bearer) => {
            let key = key.clone().or_else(|| bearer.clone()).unwrap_or_default();
            endpoints::mcp_principal(&engine, &key)
                .await?
                .map(|(p, read_only)| (p, mcp::Mode { read_only, oauth: false }))
        }
    };
    let Some((principal, mode)) = found else {
        let sent = api_key.is_some() || bearer.is_some();
        let header = if oauth_on { challenge(sent.then_some("invalid_token")) } else { None };
        let message = if oauth_on { "sign in with OAuth or use an API key with MCP access" } else { "an API key with MCP access is required" };
        return Ok(with_challenge(
            StatusCode::UNAUTHORIZED,
            majan_core::mcp::error(Value::Null, majan_core::mcp::INVALID_REQUEST, message),
            header,
        ));
    };
    let body = request.content().map(|b| b.to_vec()).unwrap_or_default();
    let answer = mcp::handle(&engine, principal, Some(ip), &body, mode).await?;
    let status = StatusCode::from_u16(answer.status).unwrap_or(StatusCode::OK);
    if answer.insufficient_scope {
        let header = challenge(Some("insufficient_scope"));
        return Ok(with_challenge(status, answer.body.unwrap_or(Value::Null), header));
    }
    Ok(match answer.body {
        Some(body) => (status, Json(body)).into_response(),
        None => status.into_response(),
    })
}

/// No server-to-client stream and no sessions to end.
pub async fn not_allowed() -> StatusCode {
    StatusCode::METHOD_NOT_ALLOWED
}
