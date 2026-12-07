//! An app user's own data: export it (the right of access) and erase it
//! (the right to be forgotten).
//!
//! Export covers the account and what Majan keeps about it: sign-in
//! identities, passkeys, sessions, apps it signed in to, policies, and what
//! the logs say it did. Secrets (password hash, token hashes, passkey keys)
//! are never part of it. Content rows are not: collections have no owner, so
//! which rows are someone's is the app's own model.
//!
//! Forget deletes the account with everything tied to it, and removes the
//! person from the logs: their actor becomes `user:forgotten` and the address
//! they acted from is cleared. Backups made before keep the account until
//! they rotate out, and flow runs keep trigger payloads until their retention.

use serde_json::{Value, json};
use sqlx::{AssertSqlSafe, Postgres, Row, Transaction};

use super::engine::Engine;

/// The actor that replaces a forgotten user in the logs.
pub const FORGOTTEN: &str = "user:forgotten";
/// Log rows given in an export, newest first.
const LOG_ROWS: i64 = 1_000;

fn db(e: sqlx::Error) -> laravel::Error {
    laravel::Error::msg(e.to_string())
}

/// Removes an account with its sessions and policy attachments (identities,
/// passkeys and OIDC tokens follow by foreign key). `table` is `users` or
/// `majan_admins`, `kind` its attachment kind. Returns false when no row was
/// deleted.
pub async fn remove_account(
    tx: &mut Transaction<'_, Postgres>,
    table: &'static str,
    kind: &'static str,
    id: i64,
) -> laravel::Result<bool> {
    let tokens = if table == "majan_admins" {
        "DELETE FROM majan_admin_tokens WHERE admin_id = $1"
    } else {
        "DELETE FROM majan_app_tokens WHERE user_id = $1"
    };
    sqlx::query(tokens).bind(id).execute(&mut **tx).await.map_err(db)?;
    sqlx::query("DELETE FROM majan_policy_attachments WHERE principal_kind = $1 AND principal_id = $2")
        .bind(kind)
        .bind(id)
        .execute(&mut **tx)
        .await
        .map_err(db)?;
    let n = sqlx::query(AssertSqlSafe(format!("DELETE FROM {table} WHERE id = $1")))
        .bind(id)
        .execute(&mut **tx)
        .await
        .map_err(db)?
        .rows_affected();
    Ok(n > 0)
}

/// Whether app user `id` exists inside `tenant` (any tenant when `None`).
async fn visible(engine: &Engine, id: i64, tenant: Option<i64>) -> laravel::Result<bool> {
    sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM users WHERE id = $1 AND ($2::bigint IS NULL OR tenant_id = $2))")
        .bind(id)
        .bind(tenant)
        .fetch_one(engine.pool())
        .await
        .map_err(db)
}

/// Rows of a fixed query as JSON objects; `bind` adds its parameters.
async fn rows<'q>(
    engine: &Engine,
    sql: &'static str,
    bind: impl FnOnce(
        sqlx::query::QueryScalar<'q, Postgres, Option<Value>, sqlx::postgres::PgArguments>,
    ) -> sqlx::query::QueryScalar<'q, Postgres, Option<Value>, sqlx::postgres::PgArguments>,
) -> laravel::Result<Value> {
    let q = sqlx::query_scalar(AssertSqlSafe(format!(
        "SELECT coalesce(json_agg(r), '[]'::json)::jsonb FROM ({sql}) r"
    )));
    let v = bind(q).fetch_one(engine.pool()).await.map_err(db)?;
    Ok(v.unwrap_or_else(|| json!([])))
}

/// Everything Majan keeps about app user `id`, or `None` when the user is
/// not inside `tenant`.
pub async fn export(engine: &Engine, id: i64, tenant: Option<i64>) -> laravel::Result<Option<Value>> {
    if !visible(engine, id, tenant).await? {
        return Ok(None);
    }
    let actor = format!("user:{id}");
    // Queries about the account take its id ($1).
    let owned = |sql: &'static str| rows(engine, sql, move |q| q.bind(id));
    // Log queries take the actor ($1) and the row cap ($2).
    let logged = |sql: &'static str| {
        let actor = actor.clone();
        rows(engine, sql, move |q| q.bind(actor).bind(LOG_ROWS))
    };
    let account = owned(
        "SELECT id, name, email, email_verified_at, phone, role, active, tenant_id, external_id,
                signup_pending, created_at, updated_at
         FROM users WHERE id = $1",
    )
    .await?;
    Ok(Some(json!({
        "exported_at": sqlx::types::chrono::Utc::now().to_rfc3339(),
        "account": account.get(0).cloned().unwrap_or(Value::Null),
        "identities": owned(
            "SELECT provider, subject, email, last_used_at, created_at FROM majan_user_identities
             WHERE user_id = $1 ORDER BY id"
        ).await?,
        "passkeys": owned(
            "SELECT name, backup_eligible, backed_up, last_used_at, created_at FROM majan_passkeys
             WHERE user_id = $1 ORDER BY id"
        ).await?,
        "sessions": owned(
            "SELECT ip, created_at, last_used_at, expires_at FROM majan_app_tokens
             WHERE user_id = $1 ORDER BY id"
        ).await?,
        "connected_apps": owned(
            "SELECT c.name AS app, t.scope, t.created_at, t.expires_at FROM majan_oidc_tokens t
             JOIN majan_oidc_clients c ON c.client_id = t.client_id
             WHERE t.user_id = $1 ORDER BY t.created_at"
        ).await?,
        "policies": owned(
            "SELECT policy_key, created_at FROM majan_policy_attachments
             WHERE principal_kind = 'user' AND principal_id = $1 ORDER BY id"
        ).await?,
        "activity": logged(
            "SELECT action, collection, item, ip, payload, created_at FROM majan_activity
             WHERE actor = $1 ORDER BY id DESC LIMIT $2"
        ).await?,
        "requests": logged(
            "SELECT method, route, status, ip, created_at FROM majan_request_logs
             WHERE actor = $1 ORDER BY id DESC LIMIT $2"
        ).await?,
    })))
}

/// Erases app user `id` inside `tenant`: the account and what is tied to
/// it, and the person in the logs. Returns false when there is no such user.
pub async fn forget(engine: &Engine, id: i64, tenant: Option<i64>) -> laravel::Result<bool> {
    let mut tx = engine.pool().begin().await.map_err(db)?;
    let Some(row) = sqlx::query(
        "SELECT email, phone, tenant_id FROM users WHERE id = $1 AND ($2::bigint IS NULL OR tenant_id = $2) FOR UPDATE",
    )
    .bind(id)
    .bind(tenant)
    .fetch_optional(&mut *tx)
    .await
    .map_err(db)?
    else {
        return Ok(false);
    };
    let email: Option<String> = row.try_get("email").map_err(db)?;
    let phone: Option<String> = row.try_get("phone").map_err(db)?;
    let user_tenant: Option<i64> = row.try_get("tenant_id").map_err(db)?;
    let actor = format!("user:{id}");

    // Codes sent to the person's address or phone.
    if let Some(email) = &email {
        sqlx::query(
            "DELETE FROM majan_email_challenges WHERE lower(email) = lower($1) AND tenant_id IS NOT DISTINCT FROM $2",
        )
        .bind(email)
        .bind(user_tenant)
        .execute(&mut *tx)
        .await
        .map_err(db)?;
    }
    if let Some(phone) = &phone {
        sqlx::query("DELETE FROM majan_otp_challenges WHERE phone = $1")
            .bind(phone)
            .execute(&mut *tx)
            .await
            .map_err(db)?;
    }
    // The logs keep what happened, not who it was.
    for sql in [
        "UPDATE majan_activity SET actor = $2, ip = NULL WHERE actor = $1",
        "UPDATE majan_revisions SET actor = $2 WHERE actor = $1",
        "UPDATE majan_request_logs SET actor = $2, ip = '' WHERE actor = $1",
    ] {
        sqlx::query(sql)
            .bind(&actor)
            .bind(FORGOTTEN)
            .execute(&mut *tx)
            .await
            .map_err(db)?;
    }
    // What admins did to the account carried its details (name, email, phone).
    sqlx::query("UPDATE majan_activity SET payload = NULL WHERE collection = 'users' AND item = $1")
        .bind(id)
        .execute(&mut *tx)
        .await
        .map_err(db)?;
    let removed = remove_account(&mut tx, "users", "user", id).await?;
    tx.commit().await.map_err(db)?;
    // Sessions held elsewhere (OIDC tokens are gone with the row).
    let _ = super::tokens::revoke_all_app(id).await;
    Ok(removed)
}
