//! Panel users (`majan_admins`) and application users (`users`), managed by super admins.
//! The two kinds never share a table, a token or a role scope.
use laravel::hash;
use laravel::prelude::*;
use serde::Deserialize;
use serde_json::{Value, json};
use sqlx::{AssertSqlSafe, Row};

use super::access::require_super;
use crate::models::Admin;
use crate::services::access;
use crate::services::engine::Engine;
use majan_core::ports::{AuditEntry, AuditLog};

/// Records an account change in the activity log (never a password or hash).
async fn account_audit(engine: &Engine, entry: AuditEntry) {
    if let Err(e) = engine.record(entry).await {
        tracing::error!(error = %e, "audit log write failed");
    }
}

fn account_entry(admin: &Admin, action: &str, table: &str, id: i64, ip: Option<String>, payload: Option<Value>) -> AuditEntry {
    AuditEntry {
        actor: format!("admin:{}", admin.id),
        action: action.into(),
        collection: table.into(),
        item: Some(id),
        ip,
        payload,
    }
}

fn db(e: sqlx::Error) -> laravel::Error {
    if let sqlx::Error::Database(d) = &e
        && d.is_unique_violation()
    {
        return laravel::abort_with(422, "email or phone is already used");
    }
    laravel::Error::msg(e.to_string())
}

/// `(table, attachment kind, role scope, minimum password length)`.
fn kind(k: &str) -> laravel::Result<(&'static str, &'static str, &'static str, usize)> {
    match k {
        "panel" => Ok(("majan_admins", "admin", "panel", 12)),
        "app" => Ok(("users", "user", "app", 8)),
        _ => Err(laravel::abort_with(404, "unknown user kind")),
    }
}

async fn role_exists(engine: &Engine, scope: &str, role: &str) -> laravel::Result<()> {
    let ok: bool = sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM majan_roles WHERE scope = $1 AND name = $2)")
        .bind(scope)
        .bind(role)
        .fetch_one(engine.pool())
        .await
        .map_err(db)?;
    if !ok {
        laravel::abort!(422, "unknown role `{role}`");
    }
    Ok(())
}

/// `GET /admin/users/roles`: the role names a super admin may give, per
/// scope (`public` is never a role of an account). No rules or policies.
pub async fn roles(Authenticated(admin): Authenticated<Admin>, engine: Inject<Engine>) -> laravel::Result<Json<Value>> {
    require_super(&admin)?;
    let mut out = serde_json::Map::new();
    for scope in ["panel", "app"] {
        let names: Vec<String> =
            sqlx::query_scalar("SELECT name FROM majan_roles WHERE scope = $1 AND name <> 'public' ORDER BY name")
                .bind(scope)
                .fetch_all(engine.pool())
                .await
                .map_err(db)?;
        out.insert(scope.to_owned(), json!(names));
    }
    Ok(Json(json!({ "data": out })))
}

#[laravel::query]
pub struct ListParams {
    search: Option<String>,
    limit: Option<i64>,
    offset: Option<i64>,
}

pub async fn index(
    Authenticated(admin): Authenticated<Admin>,
    engine: Inject<Engine>,
    Params(k): Params<String>,
    Query(p): Query<ListParams>,
) -> laravel::Result<Json<Value>> {
    require_super(&admin)?;
    let (table, att, _, _) = kind(&k)?;
    let extra = if table == "users" { "phone" } else { "super_admin, last_login_at, totp_enabled" };
    let like = p.search.filter(|s| !s.trim().is_empty()).map(|s| format!("%{}%", s.replace(['%', '_', '\\'], "")));
    let filter = if table == "users" {
        "$1::text IS NULL OR name ILIKE $1 OR email ILIKE $1 OR phone ILIKE $1"
    } else {
        "$1::text IS NULL OR name ILIKE $1 OR email ILIKE $1"
    };
    let rows = sqlx::query(AssertSqlSafe(format!(
        "SELECT COALESCE(json_agg(t), '[]'::json) FROM (
           SELECT u.id, u.name, u.email, u.role, u.active, u.created_at, {extra},
             COALESCE((SELECT json_agg(a.policy_key) FROM majan_policy_attachments a
                       WHERE a.principal_kind = '{att}' AND a.principal_id = u.id), '[]'::json) AS policies
           FROM {table} u WHERE {filter} ORDER BY u.id DESC LIMIT $2 OFFSET $3) t"
    )))
    .bind(&like)
    .bind(p.limit.unwrap_or(50).clamp(1, 200))
    .bind(p.offset.unwrap_or(0).max(0))
    .fetch_one(engine.pool())
    .await
    .map_err(db)?;
    let data: sqlx::types::Json<Value> = rows.try_get(0).map_err(db)?;
    let total: i64 = sqlx::query_scalar(AssertSqlSafe(format!("SELECT COUNT(*) FROM {table} u WHERE {filter}")))
        .bind(&like)
        .fetch_one(engine.pool())
        .await
        .map_err(db)?;
    Ok(Json(json!({ "data": data.0, "meta": { "total": total } })))
}

#[derive(Deserialize)]
pub struct NewUser {
    name: String,
    #[serde(default)]
    email: Option<String>,
    #[serde(default)]
    phone: Option<String>,
    password: String,
    role: String,
    #[serde(default)]
    super_admin: bool,
    #[serde(default)]
    policies: Vec<String>,
}

pub async fn store(
    Authenticated(admin): Authenticated<Admin>,
    engine: Inject<Engine>,
    Params(k): Params<String>,
    request: Request,
) -> laravel::Result<(StatusCode, Json<Value>)> {
    require_super(&admin)?;
    let request_ip = request.ip().to_string();
    let (table, att, scope, min) = kind(&k)?;
    let min = min.max(password_min(&engine, table).await?);
    let raw: Value = request.json()?;
    let u: NewUser = serde_json::from_value(raw).map_err(|e| laravel::abort_with(422, e.to_string()))?;
    if u.name.trim().is_empty() {
        laravel::abort!(422, "name is required");
    }
    if u.password.chars().count() < min {
        laravel::abort!(422, "the password must be at least {min} characters");
    }
    let email = u.email.map(|e| e.trim().to_lowercase()).filter(|e| !e.is_empty());
    if email.as_deref().is_some_and(|e| !e.contains('@')) {
        laravel::abort!(422, "invalid email");
    }
    let phone = match u.phone.filter(|p| !p.trim().is_empty()) {
        Some(p) => Some(majan_core::auth::normalize_phone(&p, &default_country().await?).map_err(crate::http::error::core)?),
        None => None,
    };
    if table == "majan_admins" && email.is_none() {
        laravel::abort!(422, "panel users need an email");
    }
    if email.is_none() && phone.is_none() {
        laravel::abort!(422, "an email or a phone number is required");
    }
    role_exists(&engine, scope, &u.role).await?;
    let password = hash::make(&u.password).await?.as_str().to_owned();

    let id: i64 = if table == "majan_admins" {
        sqlx::query_scalar(
            "INSERT INTO majan_admins (name, email, password, role, super_admin, created_at, updated_at)
             VALUES ($1, $2, $3, $4, $5, now(), now()) RETURNING id",
        )
        .bind(u.name.trim())
        .bind(&email)
        .bind(&password)
        .bind(&u.role)
        .bind(u.super_admin)
        .fetch_one(engine.pool())
        .await
        .map_err(db)?
    } else {
        sqlx::query_scalar(
            "INSERT INTO users (name, email, phone, password, role, created_at, updated_at)
             VALUES ($1, $2, $3, $4, $5, now(), now()) RETURNING id",
        )
        .bind(u.name.trim())
        .bind(&email)
        .bind(&phone)
        .bind(&password)
        .bind(&u.role)
        .fetch_one(engine.pool())
        .await
        .map_err(db)?
    };
    access::set_user_policies(&engine, att, id, &u.policies).await?;
    let entry = account_entry(&admin, "create", table, id, Some(request_ip), Some(json!({ "role": u.role, "super_admin": u.super_admin })));
    account_audit(&engine, entry).await;
    Ok((StatusCode::CREATED, Json(json!({ "data": { "id": id } }))))
}

#[derive(Deserialize)]
pub struct UserPatch {
    name: Option<String>,
    role: Option<String>,
    active: Option<bool>,
    password: Option<String>,
    super_admin: Option<bool>,
    policies: Option<Vec<String>>,
    /// Super admins can turn off a panel user's two-factor sign-in (lost device).
    #[serde(default)]
    reset_two_factor: bool,
}

pub async fn update(
    Authenticated(admin): Authenticated<Admin>,
    engine: Inject<Engine>,
    Params((k, id)): Params<(String, i64)>,
    request: Request,
) -> laravel::Result<StatusCode> {
    require_super(&admin)?;
    let request_ip = request.ip().to_string();
    let (table, att, scope, min) = kind(&k)?;
    let min = min.max(password_min(&engine, table).await?);
    let raw: Value = request.json()?;
    let p: UserPatch = serde_json::from_value(raw).map_err(|e| laravel::abort_with(422, e.to_string()))?;
    let me = table == "majan_admins" && id == admin.id;
    if me && (p.active == Some(false) || p.super_admin == Some(false)) {
        laravel::abort!(422, "you cannot deactivate or demote yourself");
    }
    if let Some(role) = &p.role {
        role_exists(&engine, scope, role).await?;
    }
    let password = match p.password.filter(|s| !s.is_empty()) {
        Some(pw) if pw.chars().count() < min => laravel::abort!(422, "the password must be at least {min} characters"),
        Some(pw) => Some(hash::make(&pw).await?.as_str().to_owned()),
        None => None,
    };
    let super_admin = if table == "majan_admins" { p.super_admin } else { None };
    let n = sqlx::query(AssertSqlSafe(format!(
        "UPDATE {table} SET name = COALESCE($2, name), role = COALESCE($3, role), active = COALESCE($4, active),
           password = COALESCE($5, password), updated_at = now() {sa} WHERE id = $1",
        // App users have no super_admin; $6 is still typed so the numbering holds.
        sa = if table == "majan_admins" { ", super_admin = COALESCE($6, super_admin)" } else { ", remember_token = CASE WHEN $6::boolean IS NULL THEN remember_token ELSE remember_token END" },
    )))
    .bind(id)
    .bind(p.name.map(|n| n.trim().to_owned()).filter(|n| !n.is_empty()))
    .bind(&p.role)
    .bind(p.active)
    .bind(&password)
    .bind(super_admin)
    .execute(engine.pool())
    .await
    .map_err(db)?
    .rows_affected();
    if n == 0 {
        laravel::abort!(404);
    }
    if password.is_some() || p.active == Some(false) {
        // Changing the password or deactivating signs the user out everywhere.
        if table == "majan_admins" {
            sqlx::query("DELETE FROM majan_admin_tokens WHERE admin_id = $1")
                .bind(id)
                .execute(engine.pool())
                .await
                .map_err(db)?;
            crate::services::mcp_oauth::revoke_admin(engine.pool(), id).await?;
        } else {
            // App sessions and OIDC access tokens alike.
            crate::services::tokens::revoke_all_app(id).await?;
        }
    }
    if p.reset_two_factor && table == "majan_admins" {
        crate::http::handlers::admin_auth::reset(id).await?;
    }
    if let Some(keys) = p.policies {
        access::set_user_policies(&engine, att, id, &keys).await?;
    }
    let entry = account_entry(&admin, "update", table, id, Some(request_ip), Some(json!({ "role": p.role, "active": p.active, "password_changed": password.is_some() })));
    account_audit(&engine, entry).await;
    Ok(StatusCode::NO_CONTENT)
}

pub async fn destroy(
    Authenticated(admin): Authenticated<Admin>,
    engine: Inject<Engine>,
    Params((k, id)): Params<(String, i64)>,
    request: Request,
) -> laravel::Result<StatusCode> {
    require_super(&admin)?;
    let (table, att, _, _) = kind(&k)?;
    if table == "majan_admins" && id == admin.id {
        laravel::abort!(422, "you cannot delete yourself");
    }
    let mut tx = engine.pool().begin().await.map_err(db)?;
    if !crate::services::user_data::remove_account(&mut tx, table, att, id).await? {
        laravel::abort!(404);
    }
    tx.commit().await.map_err(db)?;
    account_audit(&engine, account_entry(&admin, "delete", table, id, Some(request.ip().to_string()), None)).await;
    Ok(StatusCode::NO_CONTENT)
}

/// `GET /admin/users/app/{id}/export`: everything Majan keeps about an app
/// user, as a JSON download (the right of access). Audited.
pub async fn export(
    Authenticated(admin): Authenticated<Admin>,
    engine: Inject<Engine>,
    Params(id): Params<i64>,
    request: Request,
) -> laravel::Result<Response> {
    require_super(&admin)?;
    let Some(data) = crate::services::user_data::export(&engine, id).await? else {
        laravel::abort!(404);
    };
    account_audit(&engine, account_entry(&admin, "export", "users", id, Some(request.ip().to_string()), None)).await;
    let body = serde_json::to_vec_pretty(&data).map_err(|e| laravel::Error::msg(e.to_string()))?;
    Ok((
        [
            ("content-type", "application/json; charset=utf-8".to_owned()),
            (
                "content-disposition",
                format!("attachment; filename=\"user-{id}.json\""),
            ),
        ],
        body,
    )
        .into_response())
}

/// `POST /admin/users/app/{id}/forget`: deletes an app user with what is
/// tied to the account and removes them from the logs (the right to be
/// forgotten). Audited without personal data.
pub async fn forget(
    Authenticated(admin): Authenticated<Admin>,
    engine: Inject<Engine>,
    Params(id): Params<i64>,
    request: Request,
) -> laravel::Result<StatusCode> {
    require_super(&admin)?;
    if !crate::services::user_data::forget(&engine, id).await? {
        laravel::abort!(404);
    }
    account_audit(&engine, account_entry(&admin, "forget", "users", id, Some(request.ip().to_string()), None)).await;
    Ok(StatusCode::NO_CONTENT)
}

/// Calling code for local phone numbers, e.g. "966" (system settings, else the environment).
pub async fn default_country() -> laravel::Result<String> {
    Ok(crate::services::settings::security(crate::services::engine::shared()?).await?.default_country_code)
}

/// The minimum password length for this kind of account (system settings,
/// never below the built-in minimum).
async fn password_min(engine: &Engine, table: &str) -> laravel::Result<usize> {
    let s = crate::services::settings::security(engine).await?;
    Ok(usize::from(if table == "majan_admins" { s.admin_password_min } else { s.app_password_min }))
}
