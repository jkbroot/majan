//! Bearer-token guards. Tokens are random 256-bit values; only their SHA-256
//! hash is stored, so a database leak does not expose live credentials.
//! Panel and app tokens live in different tables and are checked by
//! different guards: an app token can never open the panel.

use laravel::auth::RequestGuard;
use laravel::container::singleton;
use laravel::db;
use laravel::prelude::*;

use crate::models::{Admin, User};
use crate::services::tokens;

#[singleton]
pub struct AdminTokens;

impl RequestGuard for AdminTokens {
    type User = Admin;

    async fn user(&self, request: &Request) -> laravel::Result<Option<Admin>> {
        let Some(token) = request.bearer_token() else { return Ok(None) };
        let hash = tokens::hash(token);
        // Pending tokens (password accepted, second factor missing) grant nothing.
        let row: Option<(i64, bool)> = sqlx::query_as(
            "UPDATE majan_admin_tokens SET last_used_at = now()
             WHERE token_hash = $1 AND expires_at > now() AND NOT pending RETURNING admin_id, two_factor",
        )
        .bind(&hash)
        .fetch_optional(crate::services::engine::shared()?.pool())
        .await
        .map_err(|e| laravel::Error::msg(e.to_string()))?;
        let Some((id, two_factor)) = row else { return Ok(None) };
        let Some(admin) = Admin::find(id).await?.filter(|a| a.active) else { return Ok(None) };
        crate::services::tenancy::for_admin(admin.tenant_id)?;
        crate::services::observability::set_actor(format!("admin:{}", admin.id));
        // Read by policy guard-rails (enforce_2fa); hidden values never reach logs.
        laravel::context::add_hidden("majan.two_factor", two_factor);
        // Panel access is re-checked on every request, so policy guard-rails
        // (IP allowlist, time windows) apply to sessions already signed in.
        let principal = crate::http::handlers::items::admin_principal(&admin);
        let ip = request.ip().to_string();
        let access = crate::services::access::resolve(crate::services::engine::shared()?, &principal, Some(&ip)).await?;
        Ok(access.panel.then_some(admin))
    }
}

#[singleton]
pub struct AppTokens;

impl RequestGuard for AppTokens {
    type User = User;

    async fn user(&self, request: &Request) -> laravel::Result<Option<User>> {
        let Some(token) = request.bearer_token() else { return Ok(None) };
        // Tokens from an external identity system (configured in majan.toml).
        let user = if crate::services::jwt::looks_like_jwt(token) {
            crate::services::jwt::user_for(token).await?
        } else {
            let hash = tokens::hash(token);
            let id: Option<i64> = db::query!(
                "UPDATE majan_app_tokens SET last_used_at = now()
                 WHERE token_hash = {hash} AND expires_at > now() RETURNING user_id"
            )
            .scalar::<i64>()
            .await?;
            let Some(id) = id else { return Ok(None) };
            User::find(id).await?.filter(|u| u.active)
        };
        // A user of another tenant is not signed in here.
        match user {
            Some(u) if crate::services::tenancy::for_app(u.tenant_id)? => {
                crate::services::observability::set_actor(format!("user:{}", u.id));
                Ok(Some(u))
            }
            _ => Ok(None),
        }
    }
}
