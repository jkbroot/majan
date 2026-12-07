//! Email sign-up and sign-in of app users: sign-up with a confirmation link,
//! password reset, and passwordless codes or links by email.
//!
//! Rules that hold everywhere here:
//! - Answers never say whether an address has an account: sign-up, reset
//!   and code requests answer `202` the same way, and mail leaves off the
//!   request path so timing does not tell either.
//! - A signed-up account stays `signup_pending` with an unusable password
//!   until its link is opened; the chosen password travels (hashed) in the
//!   link's record, so nobody claims an address without its inbox.
//! - Links and codes are single use, tied to the tenant, and limited per
//!   address. Links come only from the redirect URLs in the settings.
use laravel::hash;
use laravel::prelude::*;
use majan_core::auth::{
    EmailPurpose, OtpChallenge, OtpOutcome, OtpPolicy, check_password, email_link, email_message, normalize_email,
    signup_domain_allowed,
};
use majan_core::settings::Identity;
use rand::RngCore;
use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use super::app_auth::issue_for;
use crate::http::error;
use crate::models::User;
use crate::services::challenges::{self, random_secret};
use crate::services::engine::Engine;
use crate::services::{settings, tenancy, tokens};

const VERIFY_KIND: &str = "email_verify";
const RESET_KIND: &str = "password_reset";
const LOGIN_KIND: &str = "email_login";
const VERIFY_MINUTES: i64 = 24 * 60;
const RESET_MINUTES: i64 = 60;

/// Email codes live a little longer than SMS codes (mail is slower).
fn code_policy() -> OtpPolicy {
    OtpPolicy {
        ttl_seconds: 600,
        ..OtpPolicy::default()
    }
}

fn db(e: sqlx::Error) -> laravel::Error {
    error::database(e)
}

fn input<T: DeserializeOwned>(request: &Request) -> laravel::Result<T> {
    let raw: Value = request.json()?;
    serde_json::from_value(raw).map_err(|e| laravel::abort_with(422, e.to_string()))
}

fn accepted() -> (StatusCode, Json<Value>) {
    (StatusCode::ACCEPTED, Json(json!({ "sent": true })))
}

fn now_secs() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

/// Codes are stored as a keyed hash bound to the tenant and the address.
fn code_hash(tenant: Option<i64>, email: &str, code: &str) -> String {
    let key = std::env::var("APP_KEY").unwrap_or_default();
    hex::encode(Sha256::digest(
        format!("{key}:email:{}:{email}:{code}", tenant.unwrap_or(0)).as_bytes(),
    ))
}

/// A password nobody knows, for accounts that sign in another way.
async fn unusable_password() -> laravel::Result<String> {
    let mut secret = [0u8; 32];
    rand::rng().fill_bytes(&mut secret);
    Ok(hash::make(&hex::encode(secret)).await?.as_str().to_owned())
}

/// The redirect for links: the one asked for when it is allowed, else the
/// first allowed one, else none (the email then carries the bare token).
fn redirect_for(asked: Option<&str>, id: &Identity) -> laravel::Result<Option<String>> {
    match asked {
        Some(r) if id.redirect_urls.iter().any(|a| a == r) => Ok(Some(r.to_owned())),
        Some(_) => Err(laravel::abort_with(
            422,
            "redirect is not one of the allowed redirect URLs",
        )),
        None => Ok(id.redirect_urls.first().cloned()),
    }
}

/// Per-address limit on emails of every kind, counted whether or not the
/// address has an account, so a `429` reveals nothing.
async fn reserve_send(
    engine: &Engine,
    tenant: Option<i64>,
    email: &str,
    purpose: EmailPurpose,
    ip: &str,
    code: Option<&str>,
) -> laravel::Result<i64> {
    let recent: Vec<i64> = sqlx::query_scalar(
        "SELECT extract(epoch FROM created_at)::bigint FROM majan_email_challenges
         WHERE coalesce(tenant_id, 0) = coalesce($1, 0) AND email = $2 AND created_at > now() - interval '1 hour'",
    )
    .bind(tenant)
    .bind(email)
    .fetch_all(engine.pool())
    .await
    .map_err(db)?;
    code_policy()
        .can_send(now_secs(), &recent)
        .map_err(|e| laravel::abort_with(429, e.to_string()))?;
    sqlx::query_scalar(
        "INSERT INTO majan_email_challenges (tenant_id, email, purpose, code_hash, ip) VALUES ($1, $2, $3, $4, $5) RETURNING id",
    )
    .bind(tenant)
    .bind(email)
    .bind(purpose.as_str())
    .bind(code.map(|c| code_hash(tenant, email, c)))
    .bind(ip)
    .fetch_one(engine.pool())
    .await
    .map_err(db)
}

/// Sends a sign-in email in the background; failures are logged only.
async fn mail(
    engine: &Engine,
    to: String,
    purpose: EmailPurpose,
    code: Option<String>,
    link: Option<String>,
    minutes: i64,
) -> laravel::Result<()> {
    let project = settings::effective(engine).await?.project_name;
    let (subject, body) = email_message(purpose, &project, code.as_deref(), link.as_deref(), minutes);
    // With the development `log` mailer nothing leaves the server; real
    // mailers never log codes or links.
    if mail_is_logged_only() {
        tracing::warn!(to = %to, purpose = purpose.as_str(), code = ?code, link = ?link, "development sign-in email (MAIL_MAILER=log)");
    }
    tokio::spawn(async move {
        if let Err(e) = crate::services::messaging::send_email(&json!(to), &json!(subject), &json!(body)).await {
            tracing::error!(error = %e, "sign-in email failed");
        }
    });
    Ok(())
}

fn mail_is_logged_only() -> bool {
    std::env::var("MAIL_MAILER").map(|m| m.trim() == "log").unwrap_or(true)
}

/// The link (or bare token) for a long single-use token.
fn link_or_token(redirect: Option<&str>, purpose: EmailPurpose, token: &str) -> laravel::Result<String> {
    match redirect {
        Some(r) => email_link(r, purpose, token).map_err(error::core),
        None => Ok(token.to_owned()),
    }
}

async fn signup_role_exists(engine: &Engine, role: &str) -> laravel::Result<bool> {
    sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM majan_roles WHERE scope = 'app' AND name = $1)")
        .bind(role)
        .fetch_one(engine.pool())
        .await
        .map_err(db)
}

/// (id, pending, active) of the tenant's account with this address.
async fn account(engine: &Engine, tenant: Option<i64>, email: &str) -> laravel::Result<Option<(i64, bool, bool)>> {
    sqlx::query_as(
        "SELECT id, signup_pending, active FROM users WHERE email = $1 AND coalesce(tenant_id, 0) = coalesce($2, 0)",
    )
    .bind(email)
    .bind(tenant)
    .fetch_optional(engine.pool())
    .await
    .map_err(db)
}

/// Payload of a long token, checked against the tenant of this request.
fn payload_for(p: Option<Value>, tenant: Option<i64>) -> laravel::Result<Value> {
    match p {
        Some(p) if p.get("tenant").and_then(Value::as_i64) == tenant => Ok(p),
        _ => Err(laravel::abort_with(422, "the link is invalid or expired")),
    }
}

// ---- sign-up -------------------------------------------------------------------

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Register {
    email: String,
    password: String,
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    redirect: Option<String>,
}

/// `POST /auth/register`: emails a confirmation link (or, for an address
/// that already has an account, a notice to its owner).
pub async fn register(engine: Inject<Engine>, request: Request) -> laravel::Result<(StatusCode, Json<Value>)> {
    let input: Register = input(&request)?;
    let id = settings::identity(&engine).await?;
    if !id.email_signup {
        laravel::abort!(403, "sign-up with an email address is disabled");
    }
    let email = normalize_email(&input.email).map_err(error::core)?;
    if !signup_domain_allowed(&email, &id.signup_domains) {
        laravel::abort!(422, "this email domain cannot sign up");
    }
    let min = usize::from(settings::security(&engine).await?.app_password_min);
    check_password(&input.password, min).map_err(error::core)?;
    let name = input
        .name
        .as_deref()
        .map(str::trim)
        .filter(|n| !n.is_empty())
        .unwrap_or_else(|| email.split('@').next().unwrap_or_default());
    if name.chars().count() > 100 {
        laravel::abort!(422, "the name can have at most 100 characters");
    }
    let redirect = redirect_for(input.redirect.as_deref(), &id)?;
    if !signup_role_exists(&engine, &id.signup_role).await? {
        laravel::abort!(503, "sign-up is not available: its role is missing");
    }
    let tenant = tenancy::app_tenant()?;
    // Hashed on every path, so timing does not tell whether the address is known.
    let password = hash::make(&input.password).await?.as_str().to_owned();

    let existing = account(&engine, tenant, &email).await?;
    let purpose = match existing {
        Some((_, false, _)) => EmailPurpose::Exists,
        _ => EmailPurpose::Verify,
    };
    reserve_send(&engine, tenant, &email, purpose, &request.ip().to_string(), None).await?;

    let user_id = match existing {
        Some((uid, true, _)) => Some(uid),
        Some((_, false, active)) => {
            if active {
                mail(&engine, email.clone(), EmailPurpose::Exists, None, None, 0).await?;
            }
            None
        }
        None => {
            let unusable = unusable_password().await?;
            let created: Option<i64> = sqlx::query_scalar(
                "INSERT INTO users (name, email, password, role, tenant_id, active, signup_pending, created_at, updated_at)
                 VALUES ($1, $2, $3, $4, $5, true, true, now(), now())
                 ON CONFLICT DO NOTHING RETURNING id",
            )
            .bind(name)
            .bind(&email)
            .bind(&unusable)
            .bind(&id.signup_role)
            .bind(tenant)
            .fetch_optional(engine.pool())
            .await
            .map_err(db)?;
            // A concurrent sign-up won the race: it sends its own link.
            created
        }
    };
    if let Some(uid) = user_id {
        let token = random_secret(32);
        let payload = json!({ "user_id": uid, "tenant": tenant, "email": email, "password": password });
        challenges::put(VERIFY_KIND, &token, &payload, VERIFY_MINUTES * 60).await?;
        let link = link_or_token(redirect.as_deref(), EmailPurpose::Verify, &token)?;
        mail(&engine, email, EmailPurpose::Verify, None, Some(link), VERIFY_MINUTES).await?;
    }
    Ok(accepted())
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct TokenInput {
    token: String,
}

/// `POST /auth/email/verify`: confirms the address, sets the password chosen
/// at sign-up and starts a session.
pub async fn verify(engine: Inject<Engine>, request: Request) -> laravel::Result<Json<Value>> {
    let input: TokenInput = input(&request)?;
    let tenant = tenancy::app_tenant()?;
    let p = payload_for(challenges::take(VERIFY_KIND, input.token.trim()).await?, tenant)?;
    let uid = p.get("user_id").and_then(Value::as_i64).unwrap_or(0);
    let done: Option<i64> = sqlx::query_scalar(
        "UPDATE users SET password = $1, email_verified_at = now(), signup_pending = false, updated_at = now()
         WHERE id = $2 AND email = $3 AND signup_pending AND active RETURNING id",
    )
    .bind(p.get("password").and_then(Value::as_str).unwrap_or_default())
    .bind(uid)
    .bind(p.get("email").and_then(Value::as_str).unwrap_or_default())
    .fetch_optional(engine.pool())
    .await
    .map_err(db)?;
    if done.is_none() {
        laravel::abort!(422, "the link is invalid or expired");
    }
    finish_pending(uid).await?;
    let user = User::find(uid).await?.or_abort(404)?;
    issue_for(&user, &request).await
}

/// Other confirmation links of the account stop working once it is confirmed.
async fn finish_pending(uid: i64) -> laravel::Result<()> {
    let engine = crate::services::engine::shared()?;
    sqlx::query("DELETE FROM majan_auth_challenges WHERE kind = $1 AND payload->>'user_id' = $2")
        .bind(VERIFY_KIND)
        .bind(uid.to_string())
        .execute(engine.pool())
        .await
        .map_err(db)?;
    tokens::revoke_all_app(uid).await
}

// ---- password reset ------------------------------------------------------------

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Forgot {
    email: String,
    #[serde(default)]
    redirect: Option<String>,
}

/// `POST /auth/password/forgot`: emails a reset link to an active account.
pub async fn forgot(engine: Inject<Engine>, request: Request) -> laravel::Result<(StatusCode, Json<Value>)> {
    let input: Forgot = input(&request)?;
    let id = settings::identity(&engine).await?;
    let email = normalize_email(&input.email).map_err(error::core)?;
    let redirect = redirect_for(input.redirect.as_deref(), &id)?;
    let tenant = tenancy::app_tenant()?;
    reserve_send(
        &engine,
        tenant,
        &email,
        EmailPurpose::Reset,
        &request.ip().to_string(),
        None,
    )
    .await?;
    let token = random_secret(32);
    if let Some((uid, false, true)) = account(&engine, tenant, &email).await? {
        let payload = json!({ "user_id": uid, "tenant": tenant, "email": email });
        challenges::put(RESET_KIND, &token, &payload, RESET_MINUTES * 60).await?;
        let link = link_or_token(redirect.as_deref(), EmailPurpose::Reset, &token)?;
        mail(&engine, email, EmailPurpose::Reset, None, Some(link), RESET_MINUTES).await?;
    }
    Ok(accepted())
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Reset {
    token: String,
    password: String,
}

/// `POST /auth/password/reset`: sets the new password and ends every session.
pub async fn reset(engine: Inject<Engine>, request: Request) -> laravel::Result<Json<Value>> {
    let input: Reset = input(&request)?;
    // Checked before the token is used, so a weak password does not burn it.
    let min = usize::from(settings::security(&engine).await?.app_password_min);
    check_password(&input.password, min).map_err(error::core)?;
    let tenant = tenancy::app_tenant()?;
    let p = payload_for(challenges::take(RESET_KIND, input.token.trim()).await?, tenant)?;
    let uid = p.get("user_id").and_then(Value::as_i64).unwrap_or(0);
    let password = hash::make(&input.password).await?.as_str().to_owned();
    let done: Option<i64> = sqlx::query_scalar(
        "UPDATE users SET password = $1, email_verified_at = coalesce(email_verified_at, now()), updated_at = now()
         WHERE id = $2 AND email = $3 AND NOT signup_pending AND active RETURNING id",
    )
    .bind(&password)
    .bind(uid)
    .bind(p.get("email").and_then(Value::as_str).unwrap_or_default())
    .fetch_optional(engine.pool())
    .await
    .map_err(db)?;
    if done.is_none() {
        laravel::abort!(422, "the link is invalid or expired");
    }
    tokens::revoke_all_app(uid).await?;
    Ok(Json(json!({ "reset": true })))
}

// ---- passwordless codes and links --------------------------------------------

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SendCode {
    email: String,
    #[serde(default)]
    redirect: Option<String>,
}

/// `POST /auth/email-code/send`: emails a six-digit code, and a link when a
/// redirect is allowed. Nothing is sent to an address that could not sign in.
pub async fn send_code(engine: Inject<Engine>, request: Request) -> laravel::Result<(StatusCode, Json<Value>)> {
    let input: SendCode = input(&request)?;
    let id = settings::identity(&engine).await?;
    if !id.email_code_login {
        laravel::abort!(403, "sign-in with an email code is disabled");
    }
    let email = normalize_email(&input.email).map_err(error::core)?;
    let redirect = redirect_for(input.redirect.as_deref(), &id)?;
    let tenant = tenancy::app_tenant()?;
    let policy = code_policy();
    let code = policy.code_from(&mut || rand::rng().next_u32());
    let challenge = reserve_send(
        &engine,
        tenant,
        &email,
        EmailPurpose::Login,
        &request.ip().to_string(),
        Some(&code),
    )
    .await?;
    let can_sign_in = match account(&engine, tenant, &email).await? {
        Some((_, _, active)) => active,
        None => id.email_signup && signup_domain_allowed(&email, &id.signup_domains),
    };
    if can_sign_in {
        let link = match redirect {
            Some(r) => {
                let token = random_secret(32);
                let payload = json!({ "challenge": challenge, "tenant": tenant, "email": email });
                challenges::put(LOGIN_KIND, &token, &payload, policy.ttl_seconds).await?;
                Some(email_link(&r, EmailPurpose::Login, &token).map_err(error::core)?)
            }
            None => None,
        };
        mail(
            &engine,
            email,
            EmailPurpose::Login,
            Some(code),
            link,
            policy.ttl_seconds / 60,
        )
        .await?;
    }
    Ok(accepted())
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct VerifyCode {
    #[serde(default)]
    email: Option<String>,
    #[serde(default)]
    code: Option<String>,
    #[serde(default)]
    token: Option<String>,
}

/// `POST /auth/email-code/verify` with `{email, code}` or `{token}` (the
/// link): signs in, or signs up when sign-up is open.
pub async fn verify_code(engine: Inject<Engine>, request: Request) -> laravel::Result<Json<Value>> {
    let input: VerifyCode = input(&request)?;
    let id = settings::identity(&engine).await?;
    if !id.email_code_login {
        laravel::abort!(403, "sign-in with an email code is disabled");
    }
    let tenant = tenancy::app_tenant()?;
    let policy = code_policy();
    let email = match (&input.token, &input.email, &input.code) {
        (Some(token), None, None) => {
            let p = payload_for(challenges::take(LOGIN_KIND, token.trim()).await?, tenant)?;
            // The code of the same email is used up with the link.
            let used: Option<String> = sqlx::query_scalar(
                "UPDATE majan_email_challenges SET consumed_at = now()
                 WHERE id = $1 AND consumed_at IS NULL AND created_at > now() - make_interval(secs => $2) RETURNING email",
            )
            .bind(p.get("challenge").and_then(Value::as_i64).unwrap_or(0))
            .bind(policy.ttl_seconds as f64)
            .fetch_optional(engine.pool())
            .await
            .map_err(db)?;
            used.ok_or_else(|| laravel::abort_with(422, "the link is invalid or expired"))?
        }
        (None, Some(email), Some(code)) => {
            let email = normalize_email(email).map_err(error::core)?;
            check_code(&engine, tenant, &email, code, &policy).await?;
            email
        }
        _ => laravel::abort!(422, "send either email and code, or token"),
    };
    let uid = match account(&engine, tenant, &email).await? {
        Some((_, _, false)) => laravel::abort!(403, "this account is disabled"),
        Some((uid, pending, true)) => {
            // Proof of the inbox confirms the address. A pending sign-up's
            // password was never set, so it stays unusable.
            sqlx::query(
                "UPDATE users SET email_verified_at = coalesce(email_verified_at, now()), signup_pending = false, updated_at = now() WHERE id = $1",
            )
            .bind(uid)
            .execute(engine.pool())
            .await
            .map_err(db)?;
            if pending {
                finish_pending(uid).await?;
            }
            uid
        }
        None if id.email_signup && signup_domain_allowed(&email, &id.signup_domains) => {
            if !signup_role_exists(&engine, &id.signup_role).await? {
                laravel::abort!(503, "sign-up is not available: its role is missing");
            }
            let name = email.split('@').next().unwrap_or_default().to_owned();
            let created: Option<i64> = sqlx::query_scalar(
                "INSERT INTO users (name, email, password, role, tenant_id, active, email_verified_at, created_at, updated_at)
                 VALUES ($1, $2, $3, $4, $5, true, now(), now(), now())
                 ON CONFLICT DO NOTHING RETURNING id",
            )
            .bind(&name)
            .bind(&email)
            .bind(unusable_password().await?)
            .bind(&id.signup_role)
            .bind(tenant)
            .fetch_optional(engine.pool())
            .await
            .map_err(db)?;
            match created {
                Some(uid) => uid,
                None => laravel::abort!(409, "try again"),
            }
        }
        None => laravel::abort!(403, "sign-up with an email address is disabled"),
    };
    let user = User::find(uid).await?.or_abort(404)?;
    issue_for(&user, &request).await
}

/// Checks the latest code of the address, counting the attempt first so
/// parallel guesses each count.
async fn check_code(
    engine: &Engine,
    tenant: Option<i64>,
    email: &str,
    code: &str,
    policy: &OtpPolicy,
) -> laravel::Result<()> {
    let row: Option<(i64, Option<String>, i64)> = sqlx::query_as(
        "SELECT id, code_hash, extract(epoch FROM created_at)::bigint FROM majan_email_challenges
         WHERE coalesce(tenant_id, 0) = coalesce($1, 0) AND email = $2 AND purpose = 'login' AND consumed_at IS NULL
         ORDER BY id DESC LIMIT 1",
    )
    .bind(tenant)
    .bind(email)
    .fetch_optional(engine.pool())
    .await
    .map_err(db)?;
    let Some((cid, Some(stored), created_at)) = row else {
        laravel::abort!(422, "request a new code");
    };
    let reserved: Option<i32> = sqlx::query_scalar(
        "UPDATE majan_email_challenges SET attempts = attempts + 1
         WHERE id = $1 AND consumed_at IS NULL AND attempts < $2 RETURNING attempts",
    )
    .bind(cid)
    .bind(policy.max_attempts as i32)
    .fetch_optional(engine.pool())
    .await
    .map_err(db)?;
    let Some(reserved) = reserved else {
        laravel::abort!(429, "too many attempts, request a new code");
    };
    let mut ch = OtpChallenge {
        code_hash: stored.trim().to_owned(),
        created_at,
        attempts: (reserved - 1).clamp(0, 255) as u8,
    };
    let digits: String = code.chars().filter(char::is_ascii_digit).collect();
    match policy.verify(&mut ch, &code_hash(tenant, email, &digits), now_secs()) {
        OtpOutcome::Valid => {}
        OtpOutcome::Wrong { remaining } => laravel::abort!(422, "wrong code, {remaining} attempts left"),
        OtpOutcome::Expired => laravel::abort!(410, "the code expired, request a new one"),
        OtpOutcome::Locked => laravel::abort!(429, "too many attempts, request a new code"),
    }
    let consumed =
        sqlx::query("UPDATE majan_email_challenges SET consumed_at = now() WHERE id = $1 AND consumed_at IS NULL")
            .bind(cid)
            .execute(engine.pool())
            .await
            .map_err(db)?;
    if consumed.rows_affected() != 1 {
        laravel::abort!(422, "request a new code");
    }
    Ok(())
}
