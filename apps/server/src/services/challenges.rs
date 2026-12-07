//! Short-lived, single-use values for sign-in: OAuth state, one-time login
//! codes and passkey challenges. Only a hash of the key is stored, and a
//! value is taken with `DELETE … RETURNING`, so it works once even when two
//! requests race.

use serde_json::Value;
use sha2::{Digest, Sha256};

use super::engine::shared;

fn db(e: sqlx::Error) -> laravel::Error {
    crate::http::error::database(e)
}

fn key_hash(key: &str) -> String {
    hex::encode(Sha256::digest(key.as_bytes()))
}

/// A random URL-safe secret of `bytes` random bytes (hex).
pub fn random_secret(bytes: usize) -> String {
    use rand::RngCore;
    let mut buf = vec![0u8; bytes];
    rand::rng().fill_bytes(&mut buf);
    hex::encode(buf)
}

/// Stores `payload` under `key` for `ttl_secs`.
pub async fn put(kind: &str, key: &str, payload: &Value, ttl_secs: i64) -> laravel::Result<()> {
    let pool = shared()?.pool();
    // Expired rows are useless; clearing them here keeps the table small.
    sqlx::query("DELETE FROM majan_auth_challenges WHERE expires_at < now() - interval '1 hour'")
        .execute(pool)
        .await
        .map_err(db)?;
    sqlx::query(
        "INSERT INTO majan_auth_challenges (kind, key_hash, payload, expires_at)
         VALUES ($1, $2, $3, now() + make_interval(secs => $4))",
    )
    .bind(kind)
    .bind(key_hash(key))
    .bind(sqlx::types::Json(payload))
    .bind(ttl_secs as f64)
    .execute(pool)
    .await
    .map_err(db)?;
    Ok(())
}

/// Takes the value stored under `key`: `None` when unknown, used or expired.
pub async fn take(kind: &str, key: &str) -> laravel::Result<Option<Value>> {
    if key.is_empty() || key.len() > 512 {
        return Ok(None);
    }
    let row: Option<(sqlx::types::Json<Value>, bool)> = sqlx::query_as(
        "DELETE FROM majan_auth_challenges WHERE kind = $1 AND key_hash = $2
         RETURNING payload, expires_at > now()",
    )
    .bind(kind)
    .bind(key_hash(key))
    .fetch_optional(shared()?.pool())
    .await
    .map_err(db)?;
    Ok(row.filter(|(_, live)| *live).map(|(p, _)| p.0))
}

/// Reads the value stored under `key` without using it up.
pub async fn peek(kind: &str, key: &str) -> laravel::Result<Option<Value>> {
    if key.is_empty() || key.len() > 512 {
        return Ok(None);
    }
    let row: Option<sqlx::types::Json<Value>> = sqlx::query_scalar(
        "SELECT payload FROM majan_auth_challenges WHERE kind = $1 AND key_hash = $2 AND expires_at > now()",
    )
    .bind(kind)
    .bind(key_hash(key))
    .fetch_optional(shared()?.pool())
    .await
    .map_err(db)?;
    Ok(row.map(|p| p.0))
}
