//! Custom endpoints and API keys management (super admins), plus the public dispatcher.
use laravel::prelude::*;
use rand::RngCore;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use super::access::require_platform;
use crate::models::Admin;
use crate::services::endpoints;
use crate::services::engine::Engine;

fn db(e: sqlx::Error) -> laravel::Error {
    laravel::Error::msg(e.to_string())
}

pub async fn index(Authenticated(admin): Authenticated<Admin>, engine: Inject<Engine>) -> laravel::Result<Json<Value>> {
    require_platform(&admin)?;
    Ok(Json(json!({ "data": endpoints::load_all(&engine).await? })))
}

pub async fn save(Authenticated(admin): Authenticated<Admin>, engine: Inject<Engine>, Params(key): Params<String>, request: Request) -> laravel::Result<Json<Value>> {
    require_platform(&admin)?;
    let raw: Value = request.json()?;
    let endpoint = endpoints::save(&engine, &key, raw).await?;
    Ok(Json(json!({ "data": endpoint })))
}

pub async fn destroy(Authenticated(admin): Authenticated<Admin>, engine: Inject<Engine>, Params(key): Params<String>) -> laravel::Result<StatusCode> {
    require_platform(&admin)?;
    sqlx::query("DELETE FROM majan_endpoints WHERE key = $1").bind(&key).execute(engine.pool()).await.map_err(db)?;
    Ok(StatusCode::NO_CONTENT)
}

/// `ANY /x/{*path}`: serves custom endpoints.
pub async fn dispatch(engine: Inject<Engine>, Params(path): Params<String>, request: Request) -> laravel::Result<Response> {
    endpoints::dispatch(&engine, &path, &request).await
}

// ---- API keys -----------------------------------------------------------------

pub async fn keys(Authenticated(admin): Authenticated<Admin>, engine: Inject<Engine>) -> laravel::Result<Json<Value>> {
    require_platform(&admin)?;
    let data: sqlx::types::Json<Value> = sqlx::query_scalar(
        "SELECT COALESCE(json_agg(t), '[]'::json) FROM (SELECT id, name, prefix, policy_key, active, mcp, mcp_read_only, expires_at, last_used_at, created_at
         FROM majan_api_keys ORDER BY id DESC) t",
    )
    .fetch_one(engine.pool())
    .await
    .map_err(db)?;
    Ok(Json(json!({ "data": data.0 })))
}

#[derive(serde::Deserialize)]
struct NewKey {
    name: String,
    policy: String,
    /// Days until the key expires; none = never.
    expires_in_days: Option<u32>,
    /// Shared installs: limit the key to one tenant (slug); none = platform key.
    #[serde(default)]
    tenant: Option<String>,
    /// Also usable on the MCP server (`/api/v1/mcp`).
    #[serde(default)]
    mcp: bool,
    /// On MCP: read tools only.
    #[serde(default)]
    mcp_read_only: bool,
}

/// Creates a key and returns it once; only its hash is kept.
pub async fn create_key(Authenticated(admin): Authenticated<Admin>, engine: Inject<Engine>, request: Request) -> laravel::Result<(StatusCode, Json<Value>)> {
    require_platform(&admin)?;
    let raw: Value = request.json()?;
    let k: NewKey = serde_json::from_value(raw).map_err(|e| laravel::abort_with(422, e.to_string()))?;
    if k.name.trim().is_empty() {
        laravel::abort!(422, "name is required");
    }
    let exists: bool = sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM majan_policies WHERE key = $1)").bind(&k.policy).fetch_one(engine.pool()).await.map_err(db)?;
    if !exists {
        laravel::abort!(422, "unknown policy");
    }
    let tenant_id = match k.tenant.as_deref().filter(|t| !t.is_empty()) {
        Some(slug) => Some(crate::services::tenancy::lookup(slug).await?.ok_or_else(|| laravel::abort_with(422, "unknown tenant"))?),
        None => None,
    };
    let mut bytes = [0u8; 32];
    rand::rng().fill_bytes(&mut bytes);
    let key = format!("majan_{}", hex::encode(bytes));
    let hash = hex::encode(Sha256::digest(key.as_bytes()));
    let id: i64 = sqlx::query_scalar(
        "INSERT INTO majan_api_keys (name, prefix, key_hash, policy_key, expires_at, tenant_id, mcp, mcp_read_only, created_at, updated_at)
         VALUES ($1, $2, $3, $4, CASE WHEN $5::int IS NULL THEN NULL ELSE now() + make_interval(days => $5::int) END, $6, $7, $8, now(), now()) RETURNING id",
    )
    .bind(k.name.trim())
    .bind(&key[..12])
    .bind(&hash)
    .bind(&k.policy)
    .bind(k.expires_in_days.map(|d| d.min(3650) as i32))
    .bind(tenant_id)
    .bind(k.mcp)
    .bind(k.mcp && k.mcp_read_only)
    .fetch_one(engine.pool())
    .await
    .map_err(db)?;
    Ok((StatusCode::CREATED, Json(json!({ "data": { "id": id, "key": key } }))))
}

pub async fn revoke_key(Authenticated(admin): Authenticated<Admin>, engine: Inject<Engine>, Params(id): Params<i64>) -> laravel::Result<StatusCode> {
    require_platform(&admin)?;
    sqlx::query("DELETE FROM majan_api_keys WHERE id = $1").bind(id).execute(engine.pool()).await.map_err(db)?;
    Ok(StatusCode::NO_CONTENT)
}
