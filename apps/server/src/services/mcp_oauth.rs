//! Use-case: OAuth 2.1 for the MCP server (MCP authorization, 2025-11-25).
//! This server is both the resource server and the authorization server.
//! Rules live in `majan_core::mcp_oauth`; this module stores clients, consent
//! requests, codes and grants.
//!
//! - Clients: Client ID Metadata Documents (fetched with the address check and
//!   pinning of the flow `request` step, cached an hour) or dynamic
//!   registration. Public clients only, PKCE S256 only.
//! - Consent: `authorize` checks the request and parks it as a single-use
//!   consent request; the panel shows it to a signed-in admin, who approves or
//!   denies. Nothing the panel sends besides the decision is trusted.
//! - A grant stands for the admin who consented: the same policies as their
//!   panel session, re-checked on every call (active, panel access and its
//!   guard-rails, two-factor state, tenant pinned at consent).
//! - Only hashes of tokens and codes are stored. Refresh tokens rotate; a
//!   refresh token used twice revokes the grant.

use std::collections::HashMap;

use laravel::http::client;
use laravel::time::ToSpan;
use majan_core::mcp_oauth::{self as rules, Grant};
use majan_core::permission::Principal;
use majan_core::ports::{AuditEntry, AuditLog};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use super::challenges;
use super::engine::Engine;
use crate::models::Admin;

const CONSENT: &str = "mcp_consent";
const CODE: &str = "mcp_code";
/// Prefixes tell OAuth tokens from API keys at a glance.
pub const ACCESS_PREFIX: &str = "mcp_at_";
const REFRESH_PREFIX: &str = "mcp_rt_";
const MAX_DCR_CLIENTS: i64 = 1000;
const METADATA_MAX_BYTES: usize = 16 * 1024;

fn db(e: sqlx::Error) -> laravel::Error {
    crate::http::error::database(e)
}

fn hash(s: &str) -> String {
    hex::encode(Sha256::digest(s.as_bytes()))
}

/// The public origin, from `APP_URL` (never from the request's Host).
pub fn app_url() -> Option<String> {
    std::env::var("APP_URL")
        .ok()
        .map(|u| u.trim().trim_end_matches('/').to_owned())
        .filter(|u| !u.is_empty())
}

fn base() -> laravel::Result<String> {
    app_url().ok_or_else(|| laravel::abort_with(404, "not found"))
}

pub fn mcp_url(base: &str) -> String {
    format!("{base}/api/v1/mcp")
}

pub fn resource_metadata_url(base: &str) -> String {
    format!("{base}/.well-known/oauth-protected-resource/api/v1/mcp")
}

/// On when the setting is on and the public address is known.
pub async fn enabled(engine: &Engine) -> laravel::Result<bool> {
    Ok(app_url().is_some() && super::settings::security(engine).await?.mcp_oauth)
}

async fn require_enabled(engine: &Engine) -> laravel::Result<String> {
    if !enabled(engine).await? {
        return Err(laravel::abort_with(404, "not found"));
    }
    base()
}

/// RFC 9728 protected resource metadata.
pub async fn resource_metadata(engine: &Engine) -> laravel::Result<Value> {
    let base = require_enabled(engine).await?;
    let name = super::settings::effective(engine).await?.project_name;
    Ok(json!({
        "resource": mcp_url(&base),
        "authorization_servers": [base],
        "scopes_supported": rules::SCOPES,
        "bearer_methods_supported": ["header"],
        "resource_name": name,
    }))
}

/// RFC 8414 authorization server metadata.
pub async fn server_metadata(engine: &Engine) -> laravel::Result<Value> {
    let base = require_enabled(engine).await?;
    let ep = |p: &str| format!("{base}/api/v1/mcp/oauth/{p}");
    Ok(json!({
        "issuer": base,
        "authorization_endpoint": ep("authorize"),
        "token_endpoint": ep("token"),
        "registration_endpoint": ep("register"),
        "revocation_endpoint": ep("revoke"),
        "response_types_supported": ["code"],
        "response_modes_supported": ["query"],
        "grant_types_supported": ["authorization_code", "refresh_token"],
        "code_challenge_methods_supported": ["S256"],
        "token_endpoint_auth_methods_supported": ["none"],
        "revocation_endpoint_auth_methods_supported": ["none"],
        "scopes_supported": rules::SCOPES,
        "client_id_metadata_document_supported": true,
        "authorization_response_iss_parameter_supported": true,
    }))
}

/// An OAuth error answer (`error`, `error_description`).
#[derive(Debug)]
pub struct OAuthError {
    pub status: u16,
    pub error: &'static str,
    pub description: String,
}

impl OAuthError {
    pub fn new(status: u16, error: &'static str, description: impl Into<String>) -> Self {
        Self {
            status,
            error,
            description: description.into(),
        }
    }

    pub fn body(&self) -> Value {
        json!({ "error": self.error, "error_description": self.description })
    }
}

// ---- clients ------------------------------------------------------------------

#[derive(Debug, Clone)]
pub struct Client {
    pub client_id: String,
    pub name: String,
    pub kind: String,
    pub redirect_uris: Vec<String>,
}

/// Dynamic client registration (RFC 7591): public clients only.
pub async fn register(engine: &Engine, doc: &Value) -> Result<Value, OAuthError> {
    let meta = rules::client_meta(doc, None).map_err(|m| OAuthError::new(400, "invalid_client_metadata", m))?;
    let pool = engine.pool();
    let internal = |e: sqlx::Error| {
        tracing::error!(error = %e, "MCP client registration failed");
        OAuthError::new(500, "server_error", "registration failed")
    };
    // Registrations nobody used within a day, or not for 90 days, go.
    sqlx::query(
        "DELETE FROM majan_mcp_clients c WHERE kind = 'dcr'
           AND NOT EXISTS (SELECT 1 FROM majan_mcp_grants g WHERE g.client_id = c.client_id)
           AND ((last_used_at IS NULL AND created_at < now() - interval '1 day')
             OR COALESCE(last_used_at, created_at) < now() - interval '90 days')",
    )
    .execute(pool)
    .await
    .map_err(internal)?;
    let count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM majan_mcp_clients WHERE kind = 'dcr'")
        .fetch_one(pool)
        .await
        .map_err(internal)?;
    if count >= MAX_DCR_CLIENTS {
        return Err(OAuthError::new(
            400,
            "invalid_client_metadata",
            "too many registered clients; try again later",
        ));
    }
    let client_id = format!("mcp_client_{}", challenges::random_secret(16));
    sqlx::query("INSERT INTO majan_mcp_clients (client_id, kind, name, redirect_uris) VALUES ($1, 'dcr', $2, $3)")
        .bind(&client_id)
        .bind(&meta.name)
        .bind(sqlx::types::Json(&meta.redirect_uris))
        .execute(pool)
        .await
        .map_err(internal)?;
    Ok(json!({
        "client_id": client_id,
        "client_id_issued_at": chrono_now(),
        "client_name": meta.name,
        "redirect_uris": meta.redirect_uris,
        "grant_types": ["authorization_code", "refresh_token"],
        "response_types": ["code"],
        "token_endpoint_auth_method": "none",
    }))
}

fn chrono_now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

/// The client behind `client_id`: a registered one, or a metadata document
/// (from the cache when fetched within the hour).
pub async fn client(engine: &Engine, client_id: &str) -> laravel::Result<Option<Client>> {
    if client_id.is_empty() || client_id.len() > rules::MAX_URI_LEN {
        return Ok(None);
    }
    let metadata = rules::is_metadata_url(client_id);
    let row: Option<(String, String, sqlx::types::Json<Vec<String>>, bool)> = sqlx::query_as(
        "SELECT name, kind, redirect_uris, COALESCE(fetched_at > now() - interval '1 hour', true)
         FROM majan_mcp_clients WHERE client_id = $1",
    )
    .bind(client_id)
    .fetch_optional(engine.pool())
    .await
    .map_err(db)?;
    if let Some((name, kind, uris, fresh)) = row
        && (fresh || !metadata)
    {
        return Ok(Some(Client {
            client_id: client_id.into(),
            name,
            kind,
            redirect_uris: uris.0,
        }));
    }
    if !metadata {
        return Ok(None);
    }
    let doc = match fetch_metadata(client_id).await {
        Ok(d) => d,
        Err(e) => {
            tracing::warn!(client = client_id, error = %e, "client metadata fetch failed");
            return Ok(None);
        }
    };
    let Ok(meta) = rules::client_meta(&doc, Some(client_id)) else {
        return Ok(None);
    };
    sqlx::query(
        "INSERT INTO majan_mcp_clients (client_id, kind, name, redirect_uris, fetched_at) VALUES ($1, 'metadata', $2, $3, now())
         ON CONFLICT (client_id) DO UPDATE SET name = EXCLUDED.name, redirect_uris = EXCLUDED.redirect_uris, fetched_at = now()",
    )
    .bind(client_id)
    .bind(&meta.name)
    .bind(sqlx::types::Json(&meta.redirect_uris))
    .execute(engine.pool())
    .await
    .map_err(db)?;
    Ok(Some(Client {
        client_id: client_id.into(),
        name: meta.name,
        kind: "metadata".into(),
        redirect_uris: meta.redirect_uris,
    }))
}

/// GETs a Client ID Metadata Document: public addresses only, the checked
/// addresses pinned, no redirects, a short timeout and a size cap.
async fn fetch_metadata(url: &str) -> laravel::Result<Value> {
    let parsed = url::Url::parse(url).map_err(|_| laravel::Error::msg("invalid URL"))?;
    let host = parsed
        .host_str()
        .ok_or_else(|| laravel::Error::msg("no host"))?
        .to_owned();
    let port = parsed.port_or_known_default().unwrap_or(443);
    let addrs: Vec<std::net::SocketAddr> = tokio::net::lookup_host((host.as_str(), port))
        .await
        .map_err(|e| laravel::Error::msg(format!("cannot resolve host: {e}")))?
        .collect();
    if addrs.is_empty() || addrs.iter().any(|a| super::flows::is_private(a.ip())) {
        return Err(laravel::Error::msg("private addresses are not allowed"));
    }
    let pin_host = host.trim_start_matches('[').trim_end_matches(']').to_owned();
    let res = client::get(url)
        .header("accept", "application/json")
        .timeout(5.seconds())
        .configure_transport(move |t| {
            t.redirect(client::reqwest::redirect::Policy::none())
                .resolve_to_addrs(&pin_host, &addrs)
        })
        .await?;
    if res.status().as_u16() != 200 {
        return Err(laravel::Error::msg(format!("HTTP {}", res.status().as_u16())));
    }
    let text = res.text();
    if text.len() > METADATA_MAX_BYTES {
        return Err(laravel::Error::msg("document too large"));
    }
    serde_json::from_str(&text).map_err(|_| laravel::Error::msg("not JSON"))
}

// ---- authorization ------------------------------------------------------------

/// What `GET /authorize` does next.
pub enum Authorize {
    /// To the panel's consent page.
    Consent(String),
    /// Back to the client with an error (its redirect URI is trusted).
    ClientError(String),
    /// The client or its redirect URI is unknown: show an error, never redirect.
    Refuse(String),
}

fn with_query(uri: &str, pairs: &[(&str, &str)]) -> String {
    match url::Url::parse(uri) {
        Ok(mut u) => {
            {
                let mut q = u.query_pairs_mut();
                for (k, v) in pairs {
                    q.append_pair(k, v);
                }
            }
            u.into()
        }
        Err(_) => uri.to_owned(),
    }
}

fn error_redirect(base: &str, uri: &str, state: Option<&str>, error: &str, description: &str) -> String {
    let mut pairs = vec![("error", error), ("error_description", description), ("iss", base)];
    if let Some(s) = state {
        pairs.push(("state", s));
    }
    with_query(uri, &pairs)
}

pub async fn authorize(engine: &Engine, q: &HashMap<String, String>) -> laravel::Result<Authorize> {
    let base = require_enabled(engine).await?;
    let get = |k: &str| q.get(k).map(String::as_str).filter(|v| !v.is_empty());
    let Some(client) = client(engine, get("client_id").unwrap_or_default()).await? else {
        return Ok(Authorize::Refuse("unknown client".into()));
    };
    let Some(redirect_uri) = get("redirect_uri").filter(|r| rules::redirect_matches(&client.redirect_uris, r)) else {
        return Ok(Authorize::Refuse(
            "the redirect URI is not registered for this client".into(),
        ));
    };
    let state = get("state");
    if state.is_some_and(|s| s.len() > 512) {
        return Ok(Authorize::ClientError(error_redirect(
            &base,
            redirect_uri,
            None,
            "invalid_request",
            "state is too long",
        )));
    }
    let fail = |error: &str, description: &str| {
        Ok(Authorize::ClientError(error_redirect(
            &base,
            redirect_uri,
            state,
            error,
            description,
        )))
    };
    if get("response_type") != Some("code") {
        return fail("unsupported_response_type", "only the code flow is supported");
    }
    if get("code_challenge_method") != Some("S256") || !get("code_challenge").is_some_and(rules::challenge_ok) {
        return fail("invalid_request", "PKCE with S256 is required");
    }
    let grant = match rules::requested_scope(get("scope")) {
        Ok(g) => g,
        Err(m) => return fail("invalid_scope", &m),
    };
    if !rules::resource_ok(get("resource"), &mcp_url(&base)) {
        return fail("invalid_target", "the resource must be this MCP server");
    }
    let id = challenges::random_secret(24);
    let payload = json!({
        "client_id": client.client_id,
        "client_name": client.name,
        "kind": client.kind,
        "redirect_uri": redirect_uri,
        "code_challenge": get("code_challenge"),
        "scope": grant.scope(),
        "state": state,
    });
    challenges::put(CONSENT, &id, &payload, rules::CONSENT_TTL_SECS).await?;
    Ok(Authorize::Consent(format!("{base}/mcp/connect?request={id}")))
}

/// What the consent page shows: who asks, where the answer goes, what for.
pub async fn consent_info(engine: &Engine, id: &str) -> laravel::Result<Value> {
    require_enabled(engine).await?;
    let p = challenges::peek(CONSENT, id)
        .await?
        .ok_or_else(|| laravel::abort_with(404, "this request expired; start again from the app"))?;
    let redirect = p["redirect_uri"].as_str().unwrap_or_default();
    let host = url::Url::parse(redirect)
        .ok()
        .and_then(|u| u.host_str().map(str::to_owned))
        .unwrap_or_default();
    Ok(json!({
        "client_id": p["client_id"],
        "client_name": p["client_name"],
        "kind": p["kind"],
        "redirect_host": host,
        "redirect_uri": redirect,
        "loopback": rules::is_loopback(redirect),
        "scope": p["scope"],
        "write": Grant::from_scope(p["scope"].as_str().unwrap_or_default()) == Grant::Write,
        "binding": binding(engine).await?,
    }))
}

/// What an approval now would bind to: the tenant the panel is working in,
/// or the whole platform (shared installs only; `None` otherwise).
async fn binding(engine: &Engine) -> laravel::Result<Value> {
    if !super::tenancy::shared() {
        return Ok(Value::Null);
    }
    let tenant = match super::tenancy::current_tenant() {
        Some(id) => sqlx::query_as::<_, (String, String)>("SELECT slug, name FROM majan_tenants WHERE id = $1")
            .bind(id)
            .fetch_optional(engine.pool())
            .await
            .map_err(db)?
            .map(|(slug, name)| json!({ "id": id, "slug": slug, "name": name })),
        None => None,
    };
    Ok(json!({ "tenant": tenant, "per_schema": super::tenancy::per_schema() }))
}

/// The admin's decision; returns where the browser goes next.
pub async fn decide(
    engine: &Engine,
    admin: &Admin,
    id: &str,
    approve: bool,
    allow_write: bool,
    ip: Option<String>,
) -> laravel::Result<String> {
    let base = require_enabled(engine).await?;
    let p = challenges::take(CONSENT, id)
        .await?
        .ok_or_else(|| laravel::abort_with(404, "this request expired; start again from the app"))?;
    let redirect = p["redirect_uri"].as_str().unwrap_or_default().to_owned();
    let state = p["state"].as_str();
    if !approve {
        return Ok(error_redirect(
            &base,
            &redirect,
            state,
            "access_denied",
            "the request was denied",
        ));
    }
    let asked = Grant::from_scope(p["scope"].as_str().unwrap_or_default());
    let grant = if asked == Grant::Write && allow_write {
        Grant::Write
    } else {
        Grant::Read
    };
    let two_factor = laravel::context::get_hidden::<bool>("majan.two_factor").unwrap_or(false);
    let code = challenges::random_secret(32);
    challenges::put(
        CODE,
        &code,
        &json!({
            "client_id": p["client_id"],
            "redirect_uri": redirect,
            "code_challenge": p["code_challenge"],
            "scope": grant.scope(),
            "admin_id": admin.id,
            "tenant_id": super::tenancy::current_tenant(),
            "two_factor": two_factor,
        }),
        rules::CODE_TTL_SECS,
    )
    .await?;
    audit(
        engine,
        admin.id,
        "mcp_connect",
        None,
        ip,
        json!({ "client_id": p["client_id"], "client_name": p["client_name"], "scope": grant.scope() }),
    )
    .await;
    let mut pairs = vec![("code", code.as_str()), ("iss", base.as_str())];
    if let Some(s) = state {
        pairs.push(("state", s));
    }
    Ok(with_query(&redirect, &pairs))
}

async fn audit(engine: &Engine, admin: i64, action: &str, item: Option<i64>, ip: Option<String>, payload: Value) {
    let entry = AuditEntry {
        actor: format!("admin:{admin}"),
        action: action.into(),
        collection: "majan_mcp_grants".into(),
        item,
        ip,
        payload: Some(payload),
    };
    if let Err(e) = engine.record(entry).await {
        tracing::error!(error = %e, "audit log write failed");
    }
}

// ---- tokens -------------------------------------------------------------------

fn new_tokens() -> (String, String) {
    (
        format!("{ACCESS_PREFIX}{}", challenges::random_secret(32)),
        format!("{REFRESH_PREFIX}{}", challenges::random_secret(32)),
    )
}

fn token_answer(access: &str, refresh: &str, scope: &str) -> Value {
    json!({
        "access_token": access,
        "token_type": "Bearer",
        "expires_in": rules::ACCESS_TTL_SECS,
        "refresh_token": refresh,
        "scope": scope,
    })
}

/// `POST /token` (form-encoded).
pub async fn token(engine: &Engine, f: &HashMap<String, String>) -> Result<Value, OAuthError> {
    let base = match require_enabled(engine).await {
        Ok(b) => b,
        Err(_) => return Err(OAuthError::new(404, "invalid_request", "not found")),
    };
    let get = |k: &str| f.get(k).map(String::as_str).filter(|v| !v.is_empty());
    let internal = |e: laravel::Error| {
        tracing::error!(error = %e, "MCP token request failed");
        OAuthError::new(500, "server_error", "token request failed")
    };
    let client_id = get("client_id").ok_or_else(|| OAuthError::new(401, "invalid_client", "client_id is required"))?;
    if !rules::resource_ok(get("resource"), &mcp_url(&base)) {
        return Err(OAuthError::new(
            400,
            "invalid_target",
            "the resource must be this MCP server",
        ));
    }
    match get("grant_type") {
        Some("authorization_code") => {
            let code = get("code").unwrap_or_default();
            let Some(c) = challenges::take(CODE, code).await.map_err(internal)? else {
                return Err(OAuthError::new(
                    400,
                    "invalid_grant",
                    "the code is invalid, used or expired",
                ));
            };
            if c["client_id"].as_str() != Some(client_id) || c["redirect_uri"].as_str() != get("redirect_uri") {
                return Err(OAuthError::new(
                    400,
                    "invalid_grant",
                    "the code was issued to another client or redirect URI",
                ));
            }
            if !rules::verifier_matches(
                get("code_verifier").unwrap_or_default(),
                c["code_challenge"].as_str().unwrap_or_default(),
            ) {
                return Err(OAuthError::new(400, "invalid_grant", "PKCE verification failed"));
            }
            let scope = c["scope"].as_str().unwrap_or(rules::SCOPE_READ).to_owned();
            let (access, refresh) = new_tokens();
            // A new approval replaces the app's earlier connection for this
            // admin and tenant (a step-up from read to write, say).
            sqlx::query(
                "DELETE FROM majan_mcp_grants WHERE client_id = $1 AND admin_id = $2 AND tenant_id IS NOT DISTINCT FROM $3",
            )
            .bind(client_id)
            .bind(c["admin_id"].as_i64().unwrap_or_default())
            .bind(c["tenant_id"].as_i64())
            .execute(engine.pool())
            .await
            .map_err(|e| internal(db(e)))?;
            sqlx::query(
                "INSERT INTO majan_mcp_grants (client_id, admin_id, tenant_id, scope, two_factor, access_hash, access_expires_at, refresh_hash, refresh_expires_at)
                 SELECT $1, a.id, $3, $4, $5, $6, now() + make_interval(secs => $8), $7, now() + make_interval(secs => $9)
                 FROM majan_admins a WHERE a.id = $2 AND a.active",
            )
            .bind(client_id)
            .bind(c["admin_id"].as_i64().unwrap_or_default())
            .bind(c["tenant_id"].as_i64())
            .bind(&scope)
            .bind(c["two_factor"].as_bool().unwrap_or(false))
            .bind(hash(&access))
            .bind(hash(&refresh))
            .bind(rules::ACCESS_TTL_SECS as f64)
            .bind(rules::REFRESH_TTL_SECS as f64)
            .execute(engine.pool())
            .await
            .map_err(|e| internal(db(e)))?
            .rows_affected()
            .eq(&1)
            .then_some(())
            .ok_or_else(|| OAuthError::new(400, "invalid_grant", "the account is no longer active"))?;
            sqlx::query("UPDATE majan_mcp_clients SET last_used_at = now() WHERE client_id = $1")
                .bind(client_id)
                .execute(engine.pool())
                .await
                .map_err(|e| internal(db(e)))?;
            Ok(token_answer(&access, &refresh, &scope))
        }
        Some("refresh_token") => {
            let old = hash(get("refresh_token").unwrap_or_default());
            // The scope is settled before anything rotates: a refused refresh
            // leaves the grant as it was.
            let asked = match get("scope") {
                Some(s) => Some(rules::requested_scope(Some(s)).map_err(|m| OAuthError::new(400, "invalid_scope", m))?),
                None => None,
            };
            let held: Option<String> = sqlx::query_scalar(
                "SELECT scope FROM majan_mcp_grants WHERE refresh_hash = $1 AND client_id = $2 AND refresh_expires_at > now()",
            )
            .bind(&old)
            .bind(client_id)
            .fetch_optional(engine.pool())
            .await
            .map_err(|e| internal(db(e)))?;
            let Some(held) = held else {
                // A rotated-out refresh token used again: someone holds a copy.
                let n = sqlx::query("DELETE FROM majan_mcp_grants WHERE previous_refresh_hash = $1")
                    .bind(&old)
                    .execute(engine.pool())
                    .await
                    .map_err(|e| internal(db(e)))?
                    .rows_affected();
                if n > 0 {
                    tracing::warn!(client = client_id, "refresh token reused; the connection was revoked");
                }
                return Err(OAuthError::new(400, "invalid_grant", "the refresh token is invalid, used or expired"));
            };
            // A refresh may narrow the scope, never widen it.
            let held = Grant::from_scope(&held);
            if asked == Some(Grant::Write) && held == Grant::Read {
                return Err(OAuthError::new(400, "invalid_scope", "a refresh cannot widen the scope"));
            }
            let scope = asked.unwrap_or(held).scope();
            let (access, refresh) = new_tokens();
            let rotated = sqlx::query(
                "UPDATE majan_mcp_grants SET access_hash = $3, access_expires_at = now() + make_interval(secs => $5),
                        previous_refresh_hash = refresh_hash, refresh_hash = $4, scope = $7,
                        refresh_expires_at = LEAST(now() + make_interval(secs => $6), created_at + make_interval(days => $8)),
                        last_used_at = now()
                 WHERE refresh_hash = $1 AND client_id = $2 AND refresh_expires_at > now()",
            )
            .bind(&old)
            .bind(client_id)
            .bind(hash(&access))
            .bind(hash(&refresh))
            .bind(rules::ACCESS_TTL_SECS as f64)
            .bind(rules::REFRESH_TTL_SECS as f64)
            .bind(scope)
            .bind(rules::MAX_GRANT_DAYS)
            .execute(engine.pool())
            .await
            .map_err(|e| internal(db(e)))?
            .rows_affected();
            if rotated != 1 {
                // Another request rotated it first.
                return Err(OAuthError::new(400, "invalid_grant", "the refresh token is invalid, used or expired"));
            }
            Ok(token_answer(&access, &refresh, scope))
        }
        _ => Err(OAuthError::new(
            400,
            "unsupported_grant_type",
            "authorization_code or refresh_token",
        )),
    }
}

/// `POST /revoke` (RFC 7009): either token ends the connection.
pub async fn revoke(engine: &Engine, f: &HashMap<String, String>) -> laravel::Result<()> {
    let (Some(token), Some(client_id)) = (f.get("token"), f.get("client_id")) else {
        return Ok(());
    };
    let h = hash(token);
    sqlx::query("DELETE FROM majan_mcp_grants WHERE client_id = $2 AND (access_hash = $1 OR refresh_hash = $1)")
        .bind(&h)
        .bind(client_id)
        .execute(engine.pool())
        .await
        .map_err(db)?;
    Ok(())
}

/// The admin behind an access token, checked like their panel session, and
/// whether the grant is read-only.
pub async fn principal(engine: &Engine, token: &str, ip: &str) -> laravel::Result<Option<(Principal, bool)>> {
    if token.len() > 200 || !enabled(engine).await? {
        return Ok(None);
    }
    let row: Option<(i64, Option<i64>, String, bool)> = sqlx::query_as(
        "UPDATE majan_mcp_grants g SET last_used_at = now()
         WHERE access_hash = $1 AND access_expires_at > now()
           AND (g.tenant_id IS NULL OR EXISTS (SELECT 1 FROM majan_tenants t WHERE t.id = g.tenant_id AND t.active))
         RETURNING admin_id, tenant_id, scope, two_factor",
    )
    .bind(hash(token))
    .fetch_optional(engine.pool())
    .await
    .map_err(db)?;
    let Some((admin_id, tenant, scope, two_factor)) = row else {
        return Ok(None);
    };
    let Some(admin) = Admin::find(admin_id).await?.filter(|a| a.active) else {
        return Ok(None);
    };
    if admin.tenant_id.is_some() && admin.tenant_id != tenant {
        return Ok(None);
    }
    super::tenancy::for_grant(tenant)?;
    super::observability::set_actor(format!("admin:{admin_id}"));
    laravel::context::add_hidden("majan.two_factor", two_factor);
    let principal = crate::http::handlers::items::admin_principal(&admin);
    let access = super::access::resolve(engine, &principal, Some(ip)).await?;
    if !access.panel {
        return Ok(None);
    }
    Ok(Some((principal, Grant::from_scope(&scope) == Grant::Read)))
}

// ---- connections (panel) ------------------------------------------------------

/// The caller's connected apps; super admins on the platform see everyone's.
pub async fn connections(engine: &Engine, admin: &Admin) -> laravel::Result<Value> {
    let all = admin.super_admin && super::tenancy::current_tenant().is_none();
    let data: sqlx::types::Json<Value> = sqlx::query_scalar(
        "SELECT COALESCE(json_agg(t), '[]'::json) FROM (
           SELECT g.id, g.client_id, COALESCE(NULLIF(c.name, ''), g.client_id) AS client_name, c.kind, g.scope,
                  g.admin_id, a.email AS admin_email, g.tenant_id, tn.slug AS tenant_slug, g.created_at, g.last_used_at, g.refresh_expires_at
           FROM majan_mcp_grants g JOIN majan_admins a ON a.id = g.admin_id
           LEFT JOIN majan_mcp_clients c ON c.client_id = g.client_id
           LEFT JOIN majan_tenants tn ON tn.id = g.tenant_id
           WHERE (g.admin_id = $1 OR $2) AND g.refresh_expires_at > now()
           ORDER BY g.created_at DESC) t",
    )
    .bind(admin.id)
    .bind(all)
    .fetch_one(engine.pool())
    .await
    .map_err(db)?;
    Ok(data.0)
}

pub async fn disconnect(engine: &Engine, admin: &Admin, id: i64, ip: Option<String>) -> laravel::Result<()> {
    let all = admin.super_admin && super::tenancy::current_tenant().is_none();
    let n = sqlx::query("DELETE FROM majan_mcp_grants WHERE id = $1 AND (admin_id = $2 OR $3)")
        .bind(id)
        .bind(admin.id)
        .bind(all)
        .execute(engine.pool())
        .await
        .map_err(db)?
        .rows_affected();
    if n == 0 {
        return Err(laravel::abort_with(404, "not found"));
    }
    audit(engine, admin.id, "mcp_disconnect", Some(id), ip, json!({})).await;
    Ok(())
}

/// Ends every connection of an admin (password change, deactivation, 2FA reset).
pub async fn revoke_admin(pool: &sqlx::PgPool, admin_id: i64) -> laravel::Result<()> {
    sqlx::query("DELETE FROM majan_mcp_grants WHERE admin_id = $1")
        .bind(admin_id)
        .execute(pool)
        .await
        .map_err(db)?;
    Ok(())
}
