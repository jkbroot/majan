//! Opaque bearer tokens: 32 random bytes, hex-encoded, stored hashed.
use laravel::db;
use rand::RngCore;
use sha2::{Digest, Sha256};

pub fn hash(token: &str) -> String {
    hex::encode(Sha256::digest(token.as_bytes()))
}

fn generate() -> String {
    let mut bytes = [0u8; 32];
    rand::rng().fill_bytes(&mut bytes);
    hex::encode(bytes)
}

/// Issues a panel token valid for `ttl_minutes`. Returns the plain token (shown once).
/// `pending` tokens only allow finishing two-factor sign-in.
pub async fn issue_admin(admin_id: i64, ttl_minutes: i64, ip: Option<String>, two_factor: bool, pending: bool) -> laravel::Result<String> {
    let token = generate();
    let token_hash = hash(&token);
    db::query!(
        "INSERT INTO majan_admin_tokens (admin_id, token_hash, ip, expires_at, two_factor, pending)
         VALUES ({admin_id}, {token_hash}, {ip}, now() + make_interval(mins => {ttl_minutes}::int), {two_factor}, {pending})"
    )
    .insert()
    .await?;
    Ok(token)
}

pub async fn issue_app(user_id: i64, ttl_minutes: i64, ip: Option<String>) -> laravel::Result<String> {
    let token = generate();
    let token_hash = hash(&token);
    db::query!(
        "INSERT INTO majan_app_tokens (user_id, token_hash, ip, expires_at)
         VALUES ({user_id}, {token_hash}, {ip}, now() + make_interval(mins => {ttl_minutes}::int))"
    )
    .insert()
    .await?;
    Ok(token)
}

pub async fn revoke_admin(token: &str) -> laravel::Result<()> {
    let token_hash = hash(token);
    db::query!("DELETE FROM majan_admin_tokens WHERE token_hash = {token_hash}").delete().await?;
    Ok(())
}

/// Ends every session of an app user (after a password change).
pub async fn revoke_all_app(user_id: i64) -> laravel::Result<()> {
    db::query!("DELETE FROM majan_app_tokens WHERE user_id = {user_id}").delete().await?;
    super::oidc::revoke_user(super::engine::shared()?.pool(), user_id).await?;
    Ok(())
}
