//! `/admin/activity`: who did what, newest first. A tenant admin reads their
//! own tenant's rows about its content, files, accounts and branding, without
//! payloads or addresses; platform settings never appear, even when a platform
//! admin changed them while working inside the tenant. Platform admins read
//! every row (optionally of one tenant).
use laravel::prelude::*;
use majan_core::ports::SchemaRepository;
use serde_json::{Value, json};
use sqlx::Row;

use crate::http::handlers::access::{require_platform, require_super};
use crate::models::Admin;
use crate::services::engine::Engine;

fn db(e: sqlx::Error) -> laravel::Error {
    laravel::Error::msg(e.to_string())
}

#[laravel::query]
pub struct ActivityParams {
    /// Rows older than this id (paging).
    before: Option<i64>,
    limit: Option<i64>,
    /// Platform admins: one tenant only.
    tenant: Option<i64>,
}

pub async fn index(
    Authenticated(admin): Authenticated<Admin>,
    engine: Inject<Engine>,
    Query(p): Query<ActivityParams>,
) -> laravel::Result<Json<Value>> {
    require_super(&admin)?;
    let platform = require_platform(&admin).is_ok();
    let (tenant, collections): (Option<i64>, Option<Vec<String>>) = if platform {
        (p.tenant, None)
    } else {
        let Some(own) = admin.tenant_id.filter(|_| crate::services::tenancy::shared()) else {
            laravel::abort!(403, "only platform or tenant admins can read the activity");
        };
        // The tenant's own matters: its collections, files and accounts.
        let mut names: Vec<String> = engine
            .list()
            .await
            .map_err(crate::http::error::port)?
            .into_iter()
            .map(|c| c.name.as_str().to_owned())
            .filter(|n| !majan_core::schema::is_system_collection(n))
            .collect();
        names.extend(["majan_files", "users", "majan_admins", "majan_flows"].map(str::to_owned));
        (Some(own), Some(names))
    };
    // Tenant admins see changes to their data, never platform tooling (assistant, model work).
    let actions: Option<Vec<&str>> = (!platform).then(|| {
        vec![
            "create", "update", "delete", "revert", "branding", "domain", "export", "forget",
            "version_create", "version_save", "version_promote", "version_delete", "comment_update", "comment_delete",
            "flow_save", "flow_delete", "flow_run",
        ]
    });
    let limit = p.limit.unwrap_or(50).clamp(1, 200);
    let rows = sqlx::query(
        "SELECT a.id, a.actor, a.action, a.collection, a.item, a.created_at::timestamptz AS created_at,
                ad.name AS admin_name, ad.tenant_id IS NULL AND ad.id IS NOT NULL AS platform_actor, u.name AS user_name,
                a.tenant_id, CASE WHEN $5 THEN a.ip END AS ip
         FROM majan_activity a
         LEFT JOIN majan_admins ad ON a.actor = 'admin:' || ad.id
         LEFT JOIN users u ON a.actor = 'user:' || u.id
         WHERE ($1::bigint IS NULL OR a.tenant_id = $1)
           AND ($2::text[] IS NULL OR a.collection = ANY($2) OR (a.collection = 'majan_tenants' AND a.item = $1))
           AND ($3::bigint IS NULL OR a.id < $3)
           AND ($6::text[] IS NULL OR a.action = ANY($6))
         ORDER BY a.id DESC
         LIMIT $4",
    )
    .bind(tenant)
    .bind(&collections)
    .bind(p.before)
    .bind(limit)
    .bind(platform)
    .bind(actions)
    .fetch_all(engine.pool())
    .await
    .map_err(db)?;
    let data: Vec<Value> = rows
        .iter()
        .map(|r| {
            let platform_actor: Option<bool> = r.try_get("platform_actor").ok();
            let admin_name: Option<String> = r.try_get("admin_name").ok().flatten();
            let user_name: Option<String> = r.try_get("user_name").ok().flatten();
            let actor: String = r.try_get("actor").unwrap_or_default();
            let kind = if platform_actor == Some(true) {
                "platform"
            } else if actor.starts_with("admin:") {
                "admin"
            } else if actor.starts_with("user:") {
                "user"
            } else {
                "system"
            };
            // Tenants see that the platform acted, not which platform admin.
            let name = match kind {
                "platform" if !platform => None,
                "admin" | "platform" => admin_name,
                "user" => user_name,
                _ => None,
            };
            let created: Option<String> = r
                .try_get::<Option<sqlx::types::chrono::DateTime<sqlx::types::chrono::Utc>>, _>("created_at")
                .ok()
                .flatten()
                .map(|t| t.to_rfc3339());
            json!({
                "id": r.try_get::<i64, _>("id").unwrap_or_default(),
                "actor_kind": kind,
                "actor_name": name,
                "action": r.try_get::<String, _>("action").unwrap_or_default(),
                "collection": r.try_get::<String, _>("collection").unwrap_or_default(),
                "item": r.try_get::<Option<i64>, _>("item").ok().flatten(),
                "created_at": created,
                "tenant_id": if platform { r.try_get::<Option<i64>, _>("tenant_id").ok().flatten() } else { None },
                "ip": r.try_get::<Option<String>, _>("ip").ok().flatten(),
            })
        })
        .collect();
    Ok(Json(json!({ "data": data })))
}
