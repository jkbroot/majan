//! Branding for each tenant (rules in `majan_core::branding`).
//!
//! - Platform admins set a display name, a colour and a logo per tenant.
//! - The panel reads the branding of the tenant it works in: before sign-in
//!   from `/server/info` (the tenant named by host, path or header), after
//!   sign-in from `/admin/branding` (the admin's tenant, or the one a
//!   platform admin picked).
//! - The logo is kept in the row and served at `/branding/logo/{key}`. The
//!   key is random and changes on every upload, so the address can be cached
//!   for good and names no tenant.

use serde_json::{Value, json};

use super::engine::Engine;
use crate::http::error;

fn db(e: sqlx::Error) -> laravel::Error {
    error::database(e)
}

/// name, brand name, colour, logo key
type Row = (String, Option<String>, Option<String>, Option<String>);

/// The branding of an active tenant, or `null` when there is none.
pub async fn of(engine: &Engine, tenant: Option<i64>) -> laravel::Result<Value> {
    let Some(tenant) = tenant else {
        return Ok(Value::Null);
    };
    let row: Option<Row> =
        sqlx::query_as("SELECT name, brand_name, brand_color, logo_key FROM majan_tenants WHERE id = $1 AND active")
            .bind(tenant)
            .fetch_optional(engine.pool())
            .await
            .map_err(db)?;
    Ok(match row {
        Some((name, brand, color, key)) => json!({
            "name": brand.unwrap_or(name),
            "color": color,
            "logo": key.map(|k| format!("/api/v1/branding/logo/{}", k.trim())),
        }),
        None => Value::Null,
    })
}

/// Sets the display name and colour (`null` clears one).
pub async fn set(engine: &Engine, tenant: i64, name: Option<&str>, color: Option<&str>) -> laravel::Result<bool> {
    let done =
        sqlx::query("UPDATE majan_tenants SET brand_name = $2, brand_color = $3, updated_at = now() WHERE id = $1")
            .bind(tenant)
            .bind(name.map(str::trim))
            .bind(color.map(str::to_ascii_lowercase))
            .execute(engine.pool())
            .await
            .map_err(db)?;
    Ok(done.rows_affected() > 0)
}

/// Stores a logo already checked by `majan_core::branding::logo_type`;
/// `None` when the tenant does not exist. Returns the new address.
pub async fn set_logo(engine: &Engine, tenant: i64, bytes: Option<(&[u8], &str)>) -> laravel::Result<Option<Value>> {
    let key = bytes.map(|_| super::challenges::random_secret(16));
    let done = sqlx::query(
        "UPDATE majan_tenants SET logo = $2, logo_type = $3, logo_key = $4, updated_at = now() WHERE id = $1",
    )
    .bind(tenant)
    .bind(bytes.map(|(b, _)| b))
    .bind(bytes.map(|(_, t)| t))
    .bind(&key)
    .execute(engine.pool())
    .await
    .map_err(db)?;
    if done.rows_affected() == 0 {
        return Ok(None);
    }
    Ok(Some(
        key.map(|k| Value::String(format!("/api/v1/branding/logo/{k}")))
            .unwrap_or(Value::Null),
    ))
}

/// A logo by its key: bytes and content type, for an active tenant only.
pub async fn logo(engine: &Engine, key: &str) -> laravel::Result<Option<(Vec<u8>, String)>> {
    if key.len() != 32 || !key.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Ok(None);
    }
    sqlx::query_as("SELECT logo, logo_type FROM majan_tenants WHERE logo_key = $1 AND active AND logo IS NOT NULL")
        .bind(key)
        .fetch_optional(engine.pool())
        .await
        .map_err(db)
}
