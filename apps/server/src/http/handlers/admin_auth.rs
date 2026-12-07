//! Panel sign-in, separate from application users: different table, token table and guard.
//! With two-factor enabled, sign-in takes two steps: password, then an authenticator
//! code (or a one-time recovery code).
use majan_core::totp;
use laravel::prelude::*;
use laravel::{crypt, hash};
use rand::RngCore;
use serde::Deserialize;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use crate::models::Admin;
use crate::services::engine::shared;
use crate::services::tokens;

const PENDING_TTL_MINUTES: i64 = 5;
const MAX_CODE_ATTEMPTS: i32 = 5;

fn db(e: sqlx::Error) -> laravel::Error {
    laravel::Error::msg(e.to_string())
}

/// Minutes a panel session lasts (system settings, else the environment).
async fn ttl() -> laravel::Result<i64> {
    Ok(i64::from(crate::services::settings::security(crate::services::engine::shared()?).await?.admin_session_minutes))
}

fn now_secs() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0)
}

#[laravel::input]
pub struct Credentials {
    email: String,
    password: String,
}

/// Same response for unknown email and wrong password (no user enumeration).
pub async fn login(request: Request) -> laravel::Result<Json<Value>> {
    let input: Credentials = request.json()?;
    let email = input.email.trim().to_lowercase();
    let admin = Admin::first_where(Admin::email.eq(email)).await?;
    let ok = match &admin {
        Some(a) => a.active && hash::check(&input.password, &a.password).await,
        None => {
            // Spend comparable time to avoid a timing oracle.
            let _ = hash::make(&input.password).await;
            false
        }
    };
    let Some(admin) = admin.filter(|_| ok) else {
        laravel::abort!(401, "invalid credentials");
    };
    complete(admin, &request).await
}

/// After the first factor (password, or a linked identity provider): panel
/// access, then the second factor when the account has one, then a session.
async fn complete(admin: Admin, request: &Request) -> laravel::Result<Json<Value>> {
    // A tenant's account signs in on its own tenant's address (or the
    // platform's), never on another tenant's; same answer as a bad password.
    if let (Some(own), Some(asked)) = (admin.tenant_id, crate::services::tenancy::requested())
        && own != asked
    {
        laravel::abort!(401, "invalid credentials");
    }
    // Deny by default: a panel user needs a policy with panel access (checked with the request IP).
    let principal = crate::http::handlers::items::admin_principal(&admin);
    let ip = request.ip().to_string();
    let access = crate::services::access::resolve(shared()?, &principal, Some(&ip)).await?;
    if !access.panel {
        laravel::abort!(403, "this account has no panel access");
    }
    if admin.totp_enabled {
        let challenge = tokens::issue_admin(admin.id, PENDING_TTL_MINUTES, Some(ip), false, true).await?;
        return Ok(Json(json!({ "two_factor_required": true, "challenge": challenge, "expires_in": PENDING_TTL_MINUTES * 60 })));
    }
    let ttl = ttl().await?;
    let token = tokens::issue_admin(admin.id, ttl, Some(ip), false, false).await?;
    sqlx::query("UPDATE majan_admins SET last_login_at = now() WHERE id = $1").bind(admin.id).execute(shared()?.pool()).await.map_err(db)?;
    Ok(Json(json!({ "token": token, "expires_in": ttl * 60, "user": admin })))
}

#[derive(Deserialize)]
struct SecondFactor {
    challenge: String,
    #[serde(default)]
    code: Option<String>,
    #[serde(default)]
    recovery_code: Option<String>,
}

fn recovery_hash(code: &str) -> String {
    let normalized: String = code.chars().filter(|c| c.is_ascii_alphanumeric()).collect::<String>().to_lowercase();
    hex::encode(Sha256::digest(normalized.as_bytes()))
}

/// Checks a TOTP code for `admin_id` and records its step (no replay). True when valid.
async fn check_totp(admin_id: i64, code: &str) -> laravel::Result<bool> {
    let pool = shared()?.pool();
    let row: Option<(Option<String>, Option<i64>)> = sqlx::query_as("SELECT totp_secret, totp_last_step FROM majan_admins WHERE id = $1")
        .bind(admin_id)
        .fetch_optional(pool)
        .await
        .map_err(db)?;
    let Some((Some(encrypted), last)) = row else { return Ok(false) };
    let secret_b32 = crypt::decrypt_string(&encrypted)?;
    let secret = totp::base32_decode(&secret_b32).ok_or_else(|| laravel::Error::msg("corrupt TOTP secret"))?;
    let Some(step) = totp::verify(&secret, code, now_secs(), last) else { return Ok(false) };
    // Compare-and-set so two concurrent requests cannot both use the same code.
    let n = sqlx::query("UPDATE majan_admins SET totp_last_step = $2 WHERE id = $1 AND (totp_last_step IS NULL OR totp_last_step < $2)")
        .bind(admin_id)
        .bind(step)
        .execute(pool)
        .await
        .map_err(db)?
        .rows_affected();
    Ok(n == 1)
}

/// `POST /admin/auth/2fa/verify`: second step of sign-in.
pub async fn verify(request: Request) -> laravel::Result<Json<Value>> {
    let raw: Value = request.json()?;
    let input: SecondFactor = serde_json::from_value(raw).map_err(|e| laravel::abort_with(422, e.to_string()))?;
    let pool = shared()?.pool();
    let challenge_hash = tokens::hash(&input.challenge);
    let row: Option<(i64, i64)> = sqlx::query_as(
        "UPDATE majan_admin_tokens SET attempts = attempts + 1 WHERE token_hash = $1 AND pending AND expires_at > now()
           AND attempts < $2 RETURNING id, admin_id",
    )
    .bind(&challenge_hash)
    .bind(MAX_CODE_ATTEMPTS)
    .fetch_optional(pool)
    .await
    .map_err(db)?;
    let Some((challenge_id, admin_id)) = row else {
        laravel::abort!(401, "sign in again");
    };
    let ok = match (&input.code, &input.recovery_code) {
        (Some(code), _) => check_totp(admin_id, code).await?,
        (None, Some(rc)) => {
            // Recovery codes are single use: remove the matching hash atomically.
            let h = recovery_hash(rc);
            sqlx::query("UPDATE majan_admins SET recovery_codes = recovery_codes - $2 WHERE id = $1 AND recovery_codes ? $2")
                .bind(admin_id)
                .bind(&h)
                .execute(pool)
                .await
                .map_err(db)?
                .rows_affected()
                == 1
        }
        _ => false,
    };
    if !ok {
        laravel::abort!(422, "invalid code");
    }
    sqlx::query("DELETE FROM majan_admin_tokens WHERE id = $1").bind(challenge_id).execute(pool).await.map_err(db)?;
    let admin = Admin::find(admin_id).await?.filter(|a| a.active).or_abort(401)?;
    let ttl = ttl().await?;
    let token = tokens::issue_admin(admin.id, ttl, Some(request.ip().to_string()), true, false).await?;
    sqlx::query("UPDATE majan_admins SET last_login_at = now() WHERE id = $1").bind(admin.id).execute(pool).await.map_err(db)?;
    Ok(Json(json!({ "token": token, "expires_in": ttl * 60, "user": admin })))
}

pub async fn me(Authenticated(admin): Authenticated<Admin>) -> Json<Admin> {
    Json(admin)
}

pub async fn logout(request: Request) -> laravel::Result<StatusCode> {
    if let Some(token) = request.bearer_token() {
        tokens::revoke_admin(token).await?;
    }
    Ok(StatusCode::NO_CONTENT)
}

/// `POST /admin/auth/2fa/setup`: creates a new secret (not active until confirmed).
pub async fn setup(Authenticated(admin): Authenticated<Admin>) -> laravel::Result<Json<Value>> {
    if admin.totp_enabled {
        laravel::abort!(409, "two-factor sign-in is already enabled");
    }
    let mut secret = [0u8; 20];
    rand::rng().fill_bytes(&mut secret);
    let b32 = totp::base32_encode(&secret);
    sqlx::query("UPDATE majan_admins SET totp_secret = $2, totp_last_step = NULL WHERE id = $1")
        .bind(admin.id)
        .bind(crypt::encrypt_string(&b32)?)
        .execute(shared()?.pool())
        .await
        .map_err(db)?;
    let issuer = crate::services::profile::load().map(|p| p.project_name.clone()).unwrap_or_else(|_| "Majan".into());
    let uri = totp::provisioning_uri(&b32, &issuer, &admin.email);
    let svg = qrcode::QrCode::new(uri.as_bytes())
        .map_err(|e| laravel::Error::msg(e.to_string()))?
        .render::<qrcode::render::svg::Color>()
        .min_dimensions(200, 200)
        .quiet_zone(true)
        .build();
    Ok(Json(json!({ "secret": b32, "uri": uri, "qr_svg": svg })))
}

#[derive(Deserialize)]
struct Code {
    code: String,
}

/// `POST /admin/auth/2fa/enable {code}`: confirms the secret and returns recovery codes (once).
pub async fn enable(Authenticated(admin): Authenticated<Admin>, request: Request) -> laravel::Result<Json<Value>> {
    let raw: Value = request.json()?;
    let input: Code = serde_json::from_value(raw).map_err(|e| laravel::abort_with(422, e.to_string()))?;
    if admin.totp_enabled {
        laravel::abort!(409, "two-factor sign-in is already enabled");
    }
    if !check_totp(admin.id, &input.code).await? {
        laravel::abort!(422, "invalid code");
    }
    let codes: Vec<String> = (0..10)
        .map(|_| {
            let mut b = [0u8; 5];
            rand::rng().fill_bytes(&mut b);
            let h = hex::encode(b);
            format!("{}-{}", &h[..5], &h[5..])
        })
        .collect();
    let hashes: Vec<String> = codes.iter().map(|c| recovery_hash(c)).collect();
    let pool = shared()?.pool();
    sqlx::query("UPDATE majan_admins SET totp_enabled = true, recovery_codes = $2 WHERE id = $1")
        .bind(admin.id)
        .bind(sqlx::types::Json(&hashes))
        .execute(pool)
        .await
        .map_err(db)?;
    // The current session proved the second factor just now.
    if let Some(token) = request.bearer_token() {
        sqlx::query("UPDATE majan_admin_tokens SET two_factor = true WHERE token_hash = $1").bind(tokens::hash(token)).execute(pool).await.map_err(db)?;
    }
    Ok(Json(json!({ "enabled": true, "recovery_codes": codes })))
}

/// `POST /admin/auth/2fa/disable {code}`: requires a current code.
pub async fn disable(Authenticated(admin): Authenticated<Admin>, request: Request) -> laravel::Result<StatusCode> {
    let raw: Value = request.json()?;
    let input: Code = serde_json::from_value(raw).map_err(|e| laravel::abort_with(422, e.to_string()))?;
    if !admin.totp_enabled {
        laravel::abort!(409, "two-factor sign-in is not enabled");
    }
    if !check_totp(admin.id, &input.code).await? {
        laravel::abort!(422, "invalid code");
    }
    reset(admin.id).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Turns 2FA off for a user and signs them out everywhere (also used by super admins).
pub async fn reset(admin_id: i64) -> laravel::Result<()> {
    let pool = shared()?.pool();
    sqlx::query("UPDATE majan_admins SET totp_enabled = false, totp_secret = NULL, totp_last_step = NULL, recovery_codes = NULL WHERE id = $1")
        .bind(admin_id)
        .execute(pool)
        .await
        .map_err(db)?;
    sqlx::query("DELETE FROM majan_admin_tokens WHERE admin_id = $1").bind(admin_id).execute(pool).await.map_err(db)?;
    crate::services::mcp_oauth::revoke_admin(pool, admin_id).await?;
    Ok(())
}

// ---- sign-in with an identity provider (`[[oauth_providers]]`, `panel = true`) ----

/// `GET /admin/auth/providers`: buttons for the sign-in page.
pub async fn providers() -> laravel::Result<Json<Value>> {
    let list: Vec<Value> = crate::services::oauth::panel_providers()?
        .iter()
        .map(|p| json!({ "id": p.id, "label": p.label.clone().unwrap_or_else(|| p.id.clone()), "kind": p.kind }))
        .collect();
    Ok(Json(json!({ "data": list })))
}

#[derive(Deserialize)]
struct SsoStart {
    code_challenge: String,
}

/// `POST /admin/auth/oauth/{provider}/start` → `{ url }`; the browser comes
/// back to the panel's `/login/sso` with a one-time code.
pub async fn sso_start(Params(provider): Params<String>, request: Request) -> laravel::Result<Json<Value>> {
    let raw: Value = request.json()?;
    let input: SsoStart = serde_json::from_value(raw).map_err(|e| laravel::abort_with(422, e.to_string()))?;
    let url = crate::services::oauth::start_panel(&provider, &input.code_challenge, None).await?;
    Ok(Json(json!({ "data": { "url": url } })))
}

#[derive(Deserialize)]
struct SsoExchange {
    code: String,
    code_verifier: String,
}

/// `POST /admin/auth/oauth/exchange`: the one-time code and the panel's PKCE
/// verifier; answers like a password sign-in (a session, or a 2FA challenge).
pub async fn sso_exchange(request: Request) -> laravel::Result<Json<Value>> {
    let raw: Value = request.json()?;
    let input: SsoExchange = serde_json::from_value(raw).map_err(|e| laravel::abort_with(422, e.to_string()))?;
    let admin = crate::services::oauth::exchange_panel(&input.code, &input.code_verifier).await?;
    complete(admin, &request).await
}

/// `POST /admin/auth/link/{provider}`: link a provider to the signed-in admin.
pub async fn link(Authenticated(admin): Authenticated<Admin>, Params(provider): Params<String>) -> laravel::Result<Json<Value>> {
    let url = crate::services::oauth::start_panel(&provider, "", Some(admin.id)).await?;
    Ok(Json(json!({ "data": { "url": url } })))
}

/// `GET /admin/auth/identities`
pub async fn identities(Authenticated(admin): Authenticated<Admin>) -> laravel::Result<Json<Value>> {
    Ok(Json(json!({ "data": crate::services::oauth::identities(admin.id).await? })))
}

/// `DELETE /admin/auth/identities/{id}`
pub async fn unlink(Authenticated(admin): Authenticated<Admin>, Params(id): Params<i64>) -> laravel::Result<StatusCode> {
    crate::services::oauth::unlink(admin.id, id).await?;
    Ok(StatusCode::NO_CONTENT)
}
