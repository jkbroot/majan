//! Sign-in with JWTs from another system (for example an existing Laravel app).
//!
//! Configured in `majan.toml` under `[external_jwt]`. Tokens must be signed
//! (HS256 with a shared secret, or RS256/ES256 with keys from a JWKS URL),
//! unexpired, and match the configured issuer and audience. The user is found
//! by the id claim and created on first sight when `auto_create` is on.

use majan_core::install::ExternalJwt;
use jsonwebtoken::jwk::JwkSet;
use jsonwebtoken::{Algorithm, DecodingKey, Validation, decode, decode_header};
use laravel::time::ToSpan;
use rand::RngCore;
use serde_json::{Map, Value};

use super::engine::shared;
use crate::models::User;

/// A JWT has three base64url parts; Majan' own tokens are hex.
pub fn looks_like_jwt(token: &str) -> bool {
    token.split('.').count() == 3 && token.len() > 20
}

fn db(e: sqlx::Error) -> laravel::Error {
    laravel::Error::msg(e.to_string())
}

/// The key set at `url`, cached for 10 minutes. `refresh` skips the cache,
/// for a token signed with a key the cached set does not have (rotation).
pub(crate) async fn jwks(url: &str, refresh: bool) -> laravel::Result<JwkSet> {
    let cache_key = format!("majan:jwks:{url}");
    if !refresh
        && let Some(v) = laravel::cache::get::<Value>(&cache_key).await?
        && let Ok(set) = serde_json::from_value(v)
    {
        return Ok(set);
    }
    let res = laravel::http::client::get(url).timeout(10.seconds()).await?;
    let v: Value = serde_json::from_str(&res.text()).map_err(|e| laravel::Error::msg(format!("JWKS: {e}")))?;
    let set: JwkSet = serde_json::from_value(v.clone()).map_err(|e| laravel::Error::msg(format!("JWKS: {e}")))?;
    laravel::cache::put(&cache_key, v, 10.minutes()).await?;
    Ok(set)
}

/// Verifies a token and returns its claims, or `None` when it is not valid.
async fn verify(cfg: &ExternalJwt, token: &str) -> laravel::Result<Option<Map<String, Value>>> {
    let Ok(header) = decode_header(token) else { return Ok(None) };
    let (key, allowed) = match (&cfg.secret_env, &cfg.jwks_url) {
        (Some(env), _) => {
            let secret = std::env::var(env).unwrap_or_default();
            if secret.len() < 32 {
                return Err(laravel::Error::msg("external JWT secret must be at least 32 characters"));
            }
            (DecodingKey::from_secret(secret.as_bytes()).map_err(|e| laravel::Error::msg(e.to_string()))?, vec![Algorithm::HS256])
        }
        (None, Some(url)) => {
            let set = jwks(url, false).await?;
            let jwk = match &header.kid {
                Some(kid) => set.find(kid),
                None if set.keys.len() == 1 => set.keys.first(),
                None => None,
            };
            let Some(jwk) = jwk else { return Ok(None) };
            let Ok(key) = DecodingKey::from_jwk(jwk) else { return Ok(None) };
            (key, vec![Algorithm::RS256, Algorithm::ES256])
        }
        (None, None) => return Ok(None),
    };
    // Pin the algorithm family to the key type ("alg: none" and key confusion are rejected).
    if !allowed.contains(&header.alg) {
        return Ok(None);
    }
    let mut v = Validation::new(header.alg);
    v.set_issuer(&[&cfg.issuer]);
    match &cfg.audience {
        Some(aud) => v.set_audience(&[aud]),
        None => v.validate_aud = false,
    }
    v.set_required_spec_claims(&["exp", "iss"]);
    v.leeway = 30;
    Ok(decode::<Map<String, Value>>(token, &key, &v).ok().map(|d| d.claims))
}

/// The app user behind an external token, or `None` when the token is not valid.
pub async fn user_for(token: &str) -> laravel::Result<Option<User>> {
    let profile = super::profile::load()?;
    let Some(cfg) = &profile.external_jwt else { return Ok(None) };
    let Some(claims) = verify(cfg, token).await? else { return Ok(None) };
    let text = |k: &str| claims.get(k).and_then(|v| v.as_str().map(str::to_owned).or_else(|| v.as_i64().map(|n| n.to_string())));
    let Some(external_id) = text(&cfg.id_claim).filter(|s| !s.is_empty() && s.len() <= 200) else { return Ok(None) };
    let role = cfg.role_for(cfg.role_claim.as_deref().and_then(|c| claims.get(c)).and_then(Value::as_str));
    let pool = shared()?.pool();

    // Identities are per tenant in shared installs, and a token only signs in
    // to the tenant it names (the X-Tenant header alone is not enough).
    let tenant = crate::services::tenancy::app_tenant()?;
    if let Some(t) = tenant {
        let Some(claim) = cfg.tenant_claim.as_deref() else {
            tracing::warn!("external JWT refused: set [external_jwt].tenant_claim in a multi-tenant install");
            return Ok(None);
        };
        let Some(slug) = text(claim).filter(|s| !s.is_empty() && s.len() <= 100) else { return Ok(None) };
        if crate::services::tenancy::lookup(&slug).await? != Some(t) {
            return Ok(None);
        }
    }
    let existing: Option<i64> = sqlx::query_scalar("SELECT id FROM users WHERE external_id = $1 AND coalesce(tenant_id, 0) = coalesce($2, 0)")
        .bind(&external_id)
        .bind(tenant)
        .fetch_optional(pool)
        .await
        .map_err(db)?;
    let id = match existing {
        Some(id) => {
            // The issuing system stays the source of truth for the role when it sends one.
            if cfg.role_claim.is_some() {
                sqlx::query("UPDATE users SET role = $2, updated_at = now() WHERE id = $1").bind(id).bind(&role).execute(pool).await.map_err(db)?;
            }
            id
        }
        None if cfg.auto_create => {
            // Emails are never used to link accounts (an unverified email could take over one);
            // the email is stored only when it is not already used.
            let email = text(&cfg.email_claim).map(|e| e.trim().to_lowercase()).filter(|e| e.contains('@'));
            let taken: bool = match &email {
                Some(e) => sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM users WHERE email = $1 AND coalesce(tenant_id, 0) = coalesce($2, 0))")
                    .bind(e)
                    .bind(tenant)
                    .fetch_one(pool)
                    .await
                    .map_err(db)?,
                None => false,
            };
            let mut secret = [0u8; 32];
            rand::rng().fill_bytes(&mut secret);
            let password = laravel::hash::make(&hex::encode(secret)).await?.as_str().to_owned();
            let name = text(&cfg.name_claim).unwrap_or_else(|| external_id.clone());
            sqlx::query_scalar(
                "INSERT INTO users (name, email, password, role, external_id, tenant_id, created_at, updated_at)
                 VALUES ($1, $2, $3, $4, $5, $6, now(), now())
                 ON CONFLICT ((coalesce(tenant_id, 0)), external_id) WHERE external_id IS NOT NULL
                 DO UPDATE SET updated_at = now() RETURNING id",
            )
            .bind(name.chars().take(200).collect::<String>())
            .bind(if taken { None } else { email })
            .bind(&password)
            .bind(&role)
            .bind(&external_id)
            .bind(tenant)
            .fetch_one(pool)
            .await
            .map_err(db)?
        }
        None => return Ok(None),
    };
    Ok(User::find(id).await?.filter(|u| u.active))
}
