//! Application end-user sign-in: email + password, and phone one-time codes.
//! Panel users sign in elsewhere (admin_auth); the two never share tokens.
use majan_core::auth::{OtpChallenge, OtpOutcome, OtpPolicy, normalize_phone};
use laravel::prelude::*;
use laravel::hash;
use rand::RngCore;
use serde::Deserialize;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use super::users::default_country;
use crate::models::User;
use crate::services::engine::Engine;
use crate::services::tokens;

fn db(e: sqlx::Error) -> laravel::Error {
    laravel::Error::msg(e.to_string())
}

/// Minutes an app session lasts (system settings, else the environment).
async fn token_ttl() -> laravel::Result<i64> {
    Ok(i64::from(crate::services::settings::security(crate::services::engine::shared()?).await?.app_session_minutes))
}

/// A session token for a user who proved who they are some other way (OAuth, passkey).
pub(crate) async fn issue_for(user: &User, request: &Request) -> laravel::Result<Json<Value>> {
    issue(user, request).await
}

async fn issue(user: &User, request: &Request) -> laravel::Result<Json<Value>> {
    let ttl = token_ttl().await?;
    let token = tokens::issue_app(user.id, ttl, Some(request.ip().to_string())).await?;
    Ok(Json(json!({ "token": token, "expires_in": ttl * 60, "user": user })))
}

#[laravel::input]
pub struct Credentials {
    email: String,
    password: String,
}

/// Same response for unknown email and wrong password (no user enumeration).
pub async fn login(engine: Inject<Engine>, request: Request) -> laravel::Result<Json<Value>> {
    let input: Credentials = request.json()?;
    let email = input.email.trim().to_lowercase();
    let tenant = crate::services::tenancy::app_tenant()?;
    let id: Option<i64> = sqlx::query_scalar("SELECT id FROM users WHERE email = $1 AND coalesce(tenant_id, 0) = coalesce($2, 0)")
        .bind(&email)
        .bind(tenant)
        .fetch_optional(engine.pool())
        .await
        .map_err(db)?;
    let user = match id {
        Some(id) => User::find(id).await?,
        None => None,
    };
    let ok = match &user {
        Some(u) => u.active && hash::check(&input.password, &u.password).await,
        None => {
            let _ = hash::make(&input.password).await;
            false
        }
    };
    let Some(user) = user.filter(|_| ok) else {
        laravel::abort!(401, "invalid credentials");
    };
    issue(&user, &request).await
}

pub async fn me(Authenticated(user): Authenticated<User>) -> Json<User> {
    Json(user)
}

// ---- phone one-time codes ---------------------------------------------------

fn now_secs() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0)
}

/// Codes are stored as a keyed hash: a database leak does not reveal live codes.
fn code_hash(phone: &str, code: &str) -> String {
    let key = std::env::var("APP_KEY").unwrap_or_default();
    hex::encode(Sha256::digest(format!("{key}:{phone}:{code}").as_bytes()))
}

#[derive(Deserialize)]
struct SendOtp {
    phone: String,
}

/// `POST /auth/otp/send`: always answers the same way, whether or not the number has an account.
pub async fn otp_send(engine: Inject<Engine>, request: Request) -> laravel::Result<(StatusCode, Json<Value>)> {
    let raw: Value = request.json()?;
    let input: SendOtp = serde_json::from_value(raw).map_err(|e| laravel::abort_with(422, e.to_string()))?;
    let phone = normalize_phone(&input.phone, &default_country().await?).map_err(crate::http::error::core)?;
    let policy = OtpPolicy::default();

    let recent: Vec<i64> = sqlx::query_scalar(
        "SELECT extract(epoch FROM created_at)::bigint FROM majan_otp_challenges
         WHERE phone = $1 AND created_at > now() - interval '1 hour'",
    )
    .bind(&phone)
    .fetch_all(engine.pool())
    .await
    .map_err(db)?;
    policy.can_send(now_secs(), &recent).map_err(|e| laravel::abort_with(429, e.to_string()))?;

    let code = policy.code_from(&mut || rand::rng().next_u32());
    sqlx::query(
        "INSERT INTO majan_otp_challenges (phone, code_hash, ip, created_at, updated_at) VALUES ($1, $2, $3, now(), now())",
    )
    .bind(&phone)
    .bind(code_hash(&phone, &code))
    .bind(request.ip().to_string())
    .execute(engine.pool())
    .await
    .map_err(db)?;

    // With the development `log` sender no SMS leaves the server, so the code is
    // logged for testing. Real senders never log codes.
    if crate::services::messaging::sms_is_logged_only() {
        tracing::warn!(phone = %phone, code = %code, "development OTP (SMS_SENDER=log)");
    }
    let text = format!("رمز التحقق: {code}\nYour verification code: {code}");
    crate::services::messaging::send_sms(&phone, &text).await?;
    Ok((StatusCode::ACCEPTED, Json(json!({ "sent": true, "expires_in": policy.ttl_seconds }))))
}

#[derive(Deserialize)]
struct VerifyOtp {
    phone: String,
    code: String,
}

/// `POST /auth/otp/verify`: checks the latest code; signs in (or signs up) the phone's user.
pub async fn otp_verify(engine: Inject<Engine>, request: Request) -> laravel::Result<Json<Value>> {
    let raw: Value = request.json()?;
    let input: VerifyOtp = serde_json::from_value(raw).map_err(|e| laravel::abort_with(422, e.to_string()))?;
    let phone = normalize_phone(&input.phone, &default_country().await?).map_err(crate::http::error::core)?;
    let policy = OtpPolicy::default();

    let row: Option<(i64, String, i64, i32)> = sqlx::query_as(
        "SELECT id, code_hash, extract(epoch FROM created_at)::bigint, attempts FROM majan_otp_challenges
         WHERE phone = $1 AND consumed_at IS NULL ORDER BY id DESC LIMIT 1",
    )
    .bind(&phone)
    .fetch_optional(engine.pool())
    .await
    .map_err(db)?;
    let Some((challenge_id, stored, created_at, _)) = row else {
        laravel::abort!(422, "request a new code");
    };
    // Reserve this attempt atomically, so parallel guesses each count.
    let reserved: Option<i32> = sqlx::query_scalar(
        "UPDATE majan_otp_challenges SET attempts = attempts + 1, updated_at = now()
         WHERE id = $1 AND consumed_at IS NULL AND attempts < $2 RETURNING attempts",
    )
    .bind(challenge_id)
    .bind(policy.max_attempts as i32)
    .fetch_optional(engine.pool())
    .await
    .map_err(db)?;
    let Some(reserved) = reserved else {
        laravel::abort!(429, "too many attempts, request a new code");
    };
    let before = (reserved - 1).clamp(0, 255) as u8;
    let mut ch = OtpChallenge { code_hash: stored, created_at, attempts: before };
    let digits: String = input.code.chars().filter(char::is_ascii_digit).collect();
    let outcome = policy.verify(&mut ch, &code_hash(&phone, &digits), now_secs());
    match outcome {
        OtpOutcome::Valid => {}
        OtpOutcome::Wrong { remaining } => laravel::abort!(422, "wrong code, {remaining} attempts left"),
        OtpOutcome::Expired => laravel::abort!(410, "the code expired, request a new one"),
        OtpOutcome::Locked => laravel::abort!(429, "too many attempts, request a new code"),
    }
    // Single use: only one request may consume the code.
    let consumed = sqlx::query("UPDATE majan_otp_challenges SET consumed_at = now() WHERE id = $1 AND consumed_at IS NULL")
        .bind(challenge_id)
        .execute(engine.pool())
        .await
        .map_err(db)?;
    if consumed.rows_affected() != 1 {
        laravel::abort!(422, "request a new code");
    }

    let tenant = crate::services::tenancy::app_tenant()?;
    let existing: Option<i64> = sqlx::query_scalar("SELECT id FROM users WHERE phone = $1 AND coalesce(tenant_id, 0) = coalesce($2, 0)")
        .bind(&phone)
        .bind(tenant)
        .fetch_optional(engine.pool())
        .await
        .map_err(db)?;
    let id = match existing {
        Some(id) => id,
        None if crate::services::settings::security(&engine).await?.otp_signup => {
            // A random password: phone accounts sign in with codes only.
            let mut secret = [0u8; 32];
            rand::rng().fill_bytes(&mut secret);
            let password = hash::make(&hex::encode(secret)).await?.as_str().to_owned();
            sqlx::query_scalar(
                "INSERT INTO users (name, phone, password, role, tenant_id, created_at, updated_at)
                 VALUES ($1, $1, $2, 'customer', $3, now(), now()) RETURNING id",
            )
            .bind(&phone)
            .bind(&password)
            .bind(tenant)
            .fetch_one(engine.pool())
            .await
            .map_err(db)?
        }
        None => laravel::abort!(403, "sign-up with a phone number is disabled"),
    };
    let user = User::find(id).await?.or_abort(404)?;
    if !user.active {
        laravel::abort!(403, "this account is disabled");
    }
    issue(&user, &request).await
}
