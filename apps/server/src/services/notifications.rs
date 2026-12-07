//! In-panel notifications for admins.

use std::collections::BTreeSet;

use majan_core::permission::Principal;
use serde_json::{Value, json};
use sqlx::Row;

use super::engine::Engine;

/// Upper bound on recipients of one notification.
const MAX_RECIPIENTS: usize = 500;
const MAX_MESSAGE: usize = 2_000;

fn db(e: sqlx::Error) -> laravel::Error {
    laravel::Error::msg(e.to_string())
}

/// A notification to create; `kind` is "message" or "approval".
pub struct NewNotification<'a> {
    pub kind: &'a str,
    pub title: Option<String>,
    pub message: String,
    pub link: Option<String>,
    pub data: Value,
}

/// Panel links must stay inside the panel: a relative path, never a scheme
/// (`javascript:`), a protocol-relative URL (`//evil`) or a backslash trick.
pub fn safe_link(link: Option<String>) -> laravel::Result<Option<String>> {
    match link.filter(|l| !l.is_empty()) {
        None => Ok(None),
        Some(l)
            if l.starts_with('/')
                && !l.starts_with("//")
                && !l.contains('\\')
                && l.len() <= 500
                && !l.chars().any(char::is_control) =>
        {
            Ok(Some(l))
        }
        Some(_) => Err(laravel::abort_with(422, "link must be a panel path starting with `/`")),
    }
}

/// Resolves a recipients spec to active admin ids. Accepts an admin id, an
/// email, `"super"` (all super admins), `{"policy": "<key>"}` (admins holding
/// the policy, super admins included) or an array of these.
pub async fn resolve_recipients(engine: &Engine, spec: &Value) -> laravel::Result<Vec<i64>> {
    let mut ids = BTreeSet::new();
    let mut specs = vec![spec];
    if let Value::Array(items) = spec {
        specs = items.iter().collect();
    }
    if specs.len() > MAX_RECIPIENTS {
        return Err(laravel::abort_with(422, "too many recipients"));
    }
    for s in specs {
        match s {
            Value::Number(n) => {
                let id = n.as_i64().ok_or_else(|| laravel::abort_with(422, "invalid admin id"))?;
                ids.extend(active_where(engine, "id = $1", json!(id)).await?);
            }
            Value::String(v) if v == "super" => ids.extend(active_where(engine, "super_admin", Value::Null).await?),
            Value::String(v) if v.contains('@') => {
                ids.extend(active_where(engine, "lower(email) = lower($1)", json!(v)).await?)
            }
            Value::String(v) => {
                let id: i64 = v
                    .trim()
                    .parse()
                    .map_err(|_| laravel::abort_with(422, format!("unknown recipient `{v}`")))?;
                ids.extend(active_where(engine, "id = $1", json!(id)).await?);
            }
            Value::Object(o) if o.get("policy").is_some_and(Value::is_string) => {
                ids.extend(policy_holders(engine, o["policy"].as_str().unwrap_or_default()).await?);
            }
            _ => {
                return Err(laravel::abort_with(
                    422,
                    "recipients must be an admin id, an email, \"super\" or {\"policy\": key}",
                ));
            }
        }
        if ids.len() > MAX_RECIPIENTS {
            return Err(laravel::abort_with(422, "too many recipients"));
        }
    }
    Ok(ids.into_iter().collect())
}

async fn active_where(engine: &Engine, cond: &str, arg: Value) -> laravel::Result<Vec<i64>> {
    // `cond` is one of the fixed strings above, never user input.
    let sql = format!("SELECT id FROM majan_admins WHERE active AND {cond} ORDER BY id LIMIT {MAX_RECIPIENTS}");
    let q = sqlx::query_scalar::<_, i64>(sqlx::AssertSqlSafe(sql));
    let q = match arg {
        Value::Null => q,
        Value::Number(n) => q.bind(n.as_i64().unwrap_or_default()),
        Value::String(s) => q.bind(s),
        _ => q,
    };
    q.fetch_all(engine.pool()).await.map_err(db)
}

/// Active admins that hold `policy` (directly or through their role, with
/// inheritance), plus super admins. Request guard-rails such as IP ranges are
/// evaluated when the admin acts, not here.
pub async fn policy_holders(engine: &Engine, policy: &str) -> laravel::Result<Vec<i64>> {
    let rows = sqlx::query("SELECT id, role, super_admin FROM majan_admins WHERE active ORDER BY id LIMIT 5000")
        .fetch_all(engine.pool())
        .await
        .map_err(db)?;
    let mut out = Vec::new();
    for r in rows {
        let (id, role, super_admin): (i64, String, bool) = (
            r.try_get("id").map_err(db)?,
            r.try_get("role").map_err(db)?,
            r.try_get("super_admin").map_err(db)?,
        );
        if super_admin {
            out.push(id);
            continue;
        }
        let access = super::access::resolve(engine, &Principal::Admin { id, role, super_admin }, None).await?;
        if access.policies.iter().any(|p| p == policy) {
            out.push(id);
        }
        if out.len() >= MAX_RECIPIENTS {
            break;
        }
    }
    Ok(out)
}

/// Stores one notification per recipient; returns how many were created.
pub async fn send(engine: &Engine, admins: &[i64], n: &NewNotification<'_>) -> laravel::Result<usize> {
    // Work for one tenant notifies that tenant's admins and platform admins only.
    let tenant = super::tenancy::current_tenant();
    let admins: Vec<i64> = if tenant.is_some() {
        sqlx::query_scalar("SELECT id FROM majan_admins WHERE id = ANY($1) AND (tenant_id IS NULL OR tenant_id = $2) ORDER BY id")
            .bind(admins)
            .bind(tenant)
            .fetch_all(engine.pool())
            .await
            .map_err(db)?
    } else {
        admins.to_vec()
    };
    let admins = admins.as_slice();
    if admins.is_empty() {
        return Ok(0);
    }
    let message: String = n.message.chars().take(MAX_MESSAGE).collect();
    let title: Option<String> = n.title.as_ref().map(|t| t.chars().take(200).collect());
    sqlx::query(
        "INSERT INTO majan_notifications (admin_id, kind, title, message, link, data, created_at, updated_at)
         SELECT a, $2, $3, $4, $5, $6, now(), now() FROM unnest($1::bigint[]) AS a",
    )
    .bind(admins)
    .bind(n.kind)
    .bind(title)
    .bind(message)
    .bind(&n.link)
    .bind(sqlx::types::Json(&n.data))
    .execute(engine.pool())
    .await
    .map_err(db)?;
    super::realtime::publish(super::realtime::Event::Notification { admins: admins.to_vec() }).await;
    Ok(admins.len())
}

/// The admin's latest notifications and unread count.
pub async fn list(engine: &Engine, admin_id: i64, limit: i64) -> laravel::Result<Value> {
    let rows = sqlx::query(
        "SELECT id, kind, title, message, link, data, extract(epoch FROM read_at)::bigint AS read_at, extract(epoch FROM created_at)::bigint AS created_at
         FROM majan_notifications WHERE admin_id = $1 ORDER BY id DESC LIMIT $2",
    )
    .bind(admin_id)
    .bind(limit.clamp(1, 100))
    .fetch_all(engine.pool())
    .await
    .map_err(db)?;
    let mut data = Vec::with_capacity(rows.len());
    for r in rows {
        let extra: Option<sqlx::types::Json<Value>> = r.try_get("data").map_err(db)?;
        data.push(json!({
            "id": r.try_get::<i64, _>("id").map_err(db)?,
            "kind": r.try_get::<String, _>("kind").map_err(db)?,
            "title": r.try_get::<Option<String>, _>("title").map_err(db)?,
            "message": r.try_get::<String, _>("message").map_err(db)?,
            "link": r.try_get::<Option<String>, _>("link").map_err(db)?,
            "data": extra.map(|j| j.0).unwrap_or(Value::Null),
            "read_at": r.try_get::<Option<i64>, _>("read_at").map_err(db)?,
            "created_at": r.try_get::<Option<i64>, _>("created_at").map_err(db)?,
        }));
    }
    let unread: i64 =
        sqlx::query_scalar("SELECT count(*) FROM majan_notifications WHERE admin_id = $1 AND read_at IS NULL")
            .bind(admin_id)
            .fetch_one(engine.pool())
            .await
            .map_err(db)?;
    Ok(json!({ "data": data, "unread": unread }))
}

/// Marks the admin's own notifications as read (`ids` empty = all).
pub async fn mark_read(engine: &Engine, admin_id: i64, ids: &[i64]) -> laravel::Result<u64> {
    let res = if ids.is_empty() {
        sqlx::query(
            "UPDATE majan_notifications SET read_at = now(), updated_at = now() WHERE admin_id = $1 AND read_at IS NULL",
        )
        .bind(admin_id)
        .execute(engine.pool())
        .await
    } else {
        sqlx::query("UPDATE majan_notifications SET read_at = now(), updated_at = now() WHERE admin_id = $1 AND read_at IS NULL AND id = ANY($2)")
            .bind(admin_id)
            .bind(ids)
            .execute(engine.pool())
            .await
    };
    let updated = res.map_err(db)?.rows_affected();
    if updated > 0 {
        // Other open tabs of this admin refresh their bell.
        super::realtime::publish(super::realtime::Event::Notification { admins: vec![admin_id] }).await;
    }
    Ok(updated)
}

/// Marks approval notifications of a decided run as read for everyone.
pub async fn close_approval(engine: &Engine, run_id: i64) -> laravel::Result<()> {
    let admins: Vec<i64> = sqlx::query_scalar(
        "UPDATE majan_notifications SET read_at = coalesce(read_at, now()), updated_at = now() WHERE kind = 'approval' AND (data->>'run_id')::bigint = $1 RETURNING admin_id",
    )
    .bind(run_id)
    .fetch_all(engine.pool())
    .await
    .map_err(db)?;
    if !admins.is_empty() {
        super::realtime::publish(super::realtime::Event::Notification { admins }).await;
    }
    Ok(())
}
