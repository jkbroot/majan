//! Storage of content versions (`majan_versions`). The rules live in
//! `majan_core::version`; `DataService` decides who may read and write them.
//! `tenant` is `Some(t)` for a tenant's request and `None` for platform work
//! or a single install, as for revisions.

use serde_json::{Map, Value};

use super::engine::Engine;

const COLUMNS: &str = "v.id, v.key, v.name, v.delta, v.author, a.name AS author_name, v.publish_at, v.publish_error, v.created_at, v.updated_at";
const FROM: &str = "majan_versions v LEFT JOIN majan_admins a ON v.author = 'admin:' || a.id::text";
const SCOPE: &str = "v.collection = $1 AND v.item = $2 AND ($3::bigint IS NULL OR v.tenant_id = $3)";

pub async fn list(
    engine: &Engine,
    tenant: Option<i64>,
    collection: &str,
    item: i64,
) -> Result<Vec<Value>, sqlx::Error> {
    let sql = format!(
        "SELECT COALESCE(json_agg(x ORDER BY x.created_at), '[]'::json) FROM (SELECT {COLUMNS} FROM {FROM} WHERE {SCOPE}) x"
    );
    let rows: sqlx::types::Json<Vec<Value>> = sqlx::query_scalar(sqlx::AssertSqlSafe(sql))
        .bind(collection)
        .bind(item)
        .bind(tenant)
        .fetch_one(engine.pool())
        .await?;
    Ok(rows.0)
}

pub async fn find(
    engine: &Engine,
    tenant: Option<i64>,
    collection: &str,
    item: i64,
    key: &str,
) -> Result<Option<Value>, sqlx::Error> {
    let sql = format!("SELECT row_to_json(x) FROM (SELECT {COLUMNS} FROM {FROM} WHERE {SCOPE} AND v.key = $4) x");
    let row: Option<sqlx::types::Json<Value>> = sqlx::query_scalar(sqlx::AssertSqlSafe(sql))
        .bind(collection)
        .bind(item)
        .bind(tenant)
        .bind(key)
        .fetch_optional(engine.pool())
        .await?;
    Ok(row.map(|j| j.0))
}

pub async fn count(engine: &Engine, tenant: Option<i64>, collection: &str, item: i64) -> Result<i64, sqlx::Error> {
    sqlx::query_scalar("SELECT COUNT(*) FROM majan_versions v WHERE v.collection = $1 AND v.item = $2 AND ($3::bigint IS NULL OR v.tenant_id = $3)")
        .bind(collection)
        .bind(item)
        .bind(tenant)
        .fetch_one(engine.pool())
        .await
}

pub struct NewVersion<'a> {
    pub tenant: Option<i64>,
    pub collection: &'a str,
    pub item: i64,
    pub key: &'a str,
    pub name: &'a str,
    pub author: String,
}

/// `false` when the key is taken.
pub async fn create(engine: &Engine, v: NewVersion<'_>) -> Result<bool, sqlx::Error> {
    let done = sqlx::query(
        "INSERT INTO majan_versions (tenant_id, collection, item, key, name, author) VALUES ($1, $2, $3, $4, $5, $6)
         ON CONFLICT DO NOTHING",
    )
    .bind(v.tenant)
    .bind(v.collection)
    .bind(v.item)
    .bind(v.key)
    .bind(v.name)
    .bind(v.author)
    .execute(engine.pool())
    .await?;
    Ok(done.rows_affected() == 1)
}

/// Changes a version; `publish_at` is `Some(None)` to unschedule.
#[allow(clippy::too_many_arguments)]
pub async fn update(
    engine: &Engine,
    tenant: Option<i64>,
    collection: &str,
    item: i64,
    key: &str,
    delta: Option<&Map<String, Value>>,
    name: Option<&str>,
    publish_at: Option<Option<&str>>,
) -> Result<bool, sqlx::Error> {
    let done = sqlx::query(
        "UPDATE majan_versions v SET
             delta = COALESCE($5, v.delta),
             name = COALESCE($6, v.name),
             publish_at = CASE WHEN $7 THEN $8::text::timestamptz ELSE v.publish_at END,
             publish_error = CASE WHEN $7 THEN NULL ELSE v.publish_error END,
             updated_at = now()
         WHERE v.collection = $1 AND v.item = $2 AND ($3::bigint IS NULL OR v.tenant_id = $3) AND v.key = $4",
    )
    .bind(collection)
    .bind(item)
    .bind(tenant)
    .bind(key)
    .bind(delta.map(|d| sqlx::types::Json(Value::Object(d.clone()))))
    .bind(name)
    .bind(publish_at.is_some())
    .bind(publish_at.flatten())
    .execute(engine.pool())
    .await?;
    Ok(done.rows_affected() == 1)
}

pub async fn delete(
    engine: &Engine,
    tenant: Option<i64>,
    collection: &str,
    item: i64,
    key: &str,
) -> Result<bool, sqlx::Error> {
    let done = sqlx::query(
        "DELETE FROM majan_versions v WHERE v.collection = $1 AND v.item = $2 AND ($3::bigint IS NULL OR v.tenant_id = $3) AND v.key = $4",
    )
    .bind(collection)
    .bind(item)
    .bind(tenant)
    .bind(key)
    .execute(engine.pool())
    .await?;
    Ok(done.rows_affected() == 1)
}

/// Every version of a deleted item goes with it. `tenant` matters with a
/// schema per tenant, where the same id exists in every tenant.
pub async fn delete_item(engine: &Engine, tenant: Option<i64>, collection: &str, item: i64) -> Result<(), sqlx::Error> {
    sqlx::query("DELETE FROM majan_versions WHERE collection = $1 AND item = $2 AND ($3::bigint IS NULL OR tenant_id = $3)")
        .bind(collection)
        .bind(item)
        .bind(tenant)
        .execute(engine.pool())
        .await?;
    Ok(())
}

/// A version due for publishing, claimed so only one scheduler runs it.
pub struct Due {
    pub tenant: Option<i64>,
    pub collection: String,
    pub item: i64,
    pub key: String,
    pub author: String,
}

pub async fn claim_due(engine: &Engine, limit: i64) -> Result<Vec<Due>, sqlx::Error> {
    let rows: Vec<(Option<i64>, String, i64, String, String)> = sqlx::query_as(
        "UPDATE majan_versions SET publish_at = NULL, updated_at = now()
         WHERE id IN (SELECT id FROM majan_versions WHERE publish_at <= now() ORDER BY publish_at LIMIT $1 FOR UPDATE SKIP LOCKED)
         RETURNING tenant_id, collection, item, key, author",
    )
    .bind(limit)
    .fetch_all(engine.pool())
    .await?;
    Ok(rows
        .into_iter()
        .map(|(tenant, collection, item, key, author)| Due {
            tenant,
            collection,
            item,
            key,
            author,
        })
        .collect())
}

pub async fn failed(engine: &Engine, due: &Due, error: &str) -> Result<(), sqlx::Error> {
    sqlx::query(
        "UPDATE majan_versions SET publish_error = $5, updated_at = now()
         WHERE collection = $1 AND item = $2 AND coalesce(tenant_id, 0) = coalesce($3, 0) AND key = $4",
    )
    .bind(&due.collection)
    .bind(due.item)
    .bind(due.tenant)
    .bind(&due.key)
    .bind(error.chars().take(500).collect::<String>())
    .execute(engine.pool())
    .await?;
    Ok(())
}

/// Who a stored author (`admin:1`, `user:2`) is now; `None` when the
/// account is gone or disabled.
async fn principal_of(engine: &Engine, author: &str) -> Result<Option<majan_core::permission::Principal>, sqlx::Error> {
    use majan_core::permission::Principal;
    let Some((kind, id)) = author.split_once(':') else {
        return Ok(None);
    };
    let Ok(id) = id.parse::<i64>() else { return Ok(None) };
    Ok(match kind {
        "admin" => sqlx::query_as::<_, (String, bool, bool)>(
            "SELECT role, super_admin, active FROM majan_admins WHERE id = $1",
        )
        .bind(id)
        .fetch_optional(engine.pool())
        .await?
        .filter(|(_, _, active)| *active)
        .map(|(role, super_admin, _)| Principal::Admin { id, role, super_admin }),
        "user" => sqlx::query_as::<_, (String, bool)>("SELECT role, active FROM users WHERE id = $1")
            .bind(id)
            .fetch_optional(engine.pool())
            .await?
            .filter(|(_, active)| *active)
            .map(|(role, _)| Principal::AppUser { id, role }),
        _ => None,
    })
}

/// Publishes the versions whose time has come, each as its author with the
/// author's permissions now. A failure is kept on the version for the panel.
pub async fn publish_due(engine: &Engine) -> laravel::Result<()> {
    let due = claim_due(engine, 50).await.map_err(crate::http::error::database)?;
    for d in due {
        let result = async {
            let principal = principal_of(engine, &d.author)
                .await
                .map_err(crate::http::error::database)?
                .ok_or_else(|| laravel::abort_with(403, "the author's account is gone or disabled"))?;
            let svc = super::data::DataService {
                engine,
                principal,
                ip: None,
                locale: None,
                depth: 0,
            };
            let scope = if super::tenancy::shared() {
                Some(match d.tenant {
                    Some(t) => super::tenancy::Scope::Tenant(t),
                    None => super::tenancy::Scope::Platform,
                })
            } else {
                None
            };
            super::tenancy::with_scope(scope, svc.promote_version(&d.collection, d.item, &d.key)).await
        }
        .await;
        match result {
            Ok(_) => {
                tracing::info!(collection = %d.collection, item = d.item, key = %d.key, "scheduled version published")
            }
            Err(e) => {
                tracing::warn!(collection = %d.collection, item = d.item, key = %d.key, error = %e, "scheduled version failed");
                failed(engine, &d, &e.to_string())
                    .await
                    .map_err(crate::http::error::database)?;
            }
        }
    }
    Ok(())
}
