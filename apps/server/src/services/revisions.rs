//! Storage of item revisions (`majan_revisions`). The rules (what changed,
//! what a revert writes, what a reader may see) live in
//! `majan_core::revision`; `DataService` decides when a revision is written
//! and who may read it.

use serde_json::{Map, Value};

use super::engine::Engine;

pub struct NewRevision<'a> {
    pub collection: &'a str,
    pub item: i64,
    pub action: &'a str,
    pub actor: String,
    pub reverted_from: Option<i64>,
    pub data: Map<String, Value>,
    pub delta: Map<String, Value>,
}

pub async fn record(engine: &Engine, r: NewRevision<'_>) -> Result<(), sqlx::Error> {
    sqlx::query(
        "INSERT INTO majan_revisions (collection, item, action, actor, reverted_from, data, delta)
         VALUES ($1, $2, $3, $4, $5, $6, $7)",
    )
    .bind(r.collection)
    .bind(r.item)
    .bind(r.action)
    .bind(r.actor)
    .bind(r.reverted_from)
    .bind(sqlx::types::Json(Value::Object(r.data)))
    .bind(sqlx::types::Json(Value::Object(r.delta)))
    .execute(engine.pool())
    .await?;
    Ok(())
}

/// The columns a revision is shown with; `actor_name` is the admin's name
/// when an admin made it.
const COLUMNS: &str = "r.id, r.action, r.actor, a.name AS actor_name, r.reverted_from, r.data, r.delta, r.created_at";
const FROM: &str = "majan_revisions r LEFT JOIN majan_admins a ON r.actor = 'admin:' || a.id::text";
const SCOPE: &str = "r.collection = $1 AND r.item = $2";

/// An item's revisions, newest first, and how many there are.
pub async fn list(
    engine: &Engine,
    collection: &str,
    item: i64,
    limit: u32,
    offset: u32,
) -> Result<(Vec<Value>, i64), sqlx::Error> {
    let sql = format!(
        "SELECT COALESCE(json_agg(x), '[]'::json) FROM (SELECT {COLUMNS} FROM {FROM} WHERE {SCOPE}
         ORDER BY r.id DESC LIMIT $3 OFFSET $4) x"
    );
    let rows: sqlx::types::Json<Vec<Value>> = sqlx::query_scalar(sqlx::AssertSqlSafe(sql))
        .bind(collection)
        .bind(item)
        .bind(i64::from(limit))
        .bind(i64::from(offset))
        .fetch_one(engine.pool())
        .await?;
    let total: i64 = sqlx::query_scalar(sqlx::AssertSqlSafe(format!(
        "SELECT COUNT(*) FROM {FROM} WHERE {SCOPE}"
    )))
    .bind(collection)
    .bind(item)
    .fetch_one(engine.pool())
    .await?;
    Ok((rows.0, total))
}

/// One revision of an item.
pub async fn find(engine: &Engine, collection: &str, item: i64, id: i64) -> Result<Option<Value>, sqlx::Error> {
    let sql = format!("SELECT row_to_json(x) FROM (SELECT {COLUMNS} FROM {FROM} WHERE {SCOPE} AND r.id = $3) x");
    let row: Option<sqlx::types::Json<Value>> = sqlx::query_scalar(sqlx::AssertSqlSafe(sql))
        .bind(collection)
        .bind(item)
        .bind(id)
        .fetch_optional(engine.pool())
        .await?;
    Ok(row.map(|j| j.0))
}

/// Items of a collection whose latest revision is a delete, newest first,
/// and how many there are.
pub async fn deleted(engine: &Engine, collection: &str, limit: u32, offset: u32) -> Result<(Vec<Value>, i64), sqlx::Error> {
    const LATEST_DELETE: &str = "r.collection = $1 AND r.action = 'delete'
         AND NOT EXISTS (SELECT 1 FROM majan_revisions n WHERE n.collection = r.collection AND n.item = r.item AND n.id > r.id)";
    let sql = format!(
        "SELECT COALESCE(json_agg(x), '[]'::json) FROM (SELECT r.item, {COLUMNS} FROM {FROM} WHERE {LATEST_DELETE}
         ORDER BY r.id DESC LIMIT $2 OFFSET $3) x"
    );
    let rows: sqlx::types::Json<Vec<Value>> = sqlx::query_scalar(sqlx::AssertSqlSafe(sql))
        .bind(collection)
        .bind(i64::from(limit))
        .bind(i64::from(offset))
        .fetch_one(engine.pool())
        .await?;
    let total: i64 = sqlx::query_scalar(sqlx::AssertSqlSafe(format!("SELECT COUNT(*) FROM majan_revisions r WHERE {LATEST_DELETE}")))
        .bind(collection)
        .fetch_one(engine.pool())
        .await?;
    Ok((rows.0, total))
}

/// The delete revision `id` of a collection, while it is still the item's
/// latest revision.
pub async fn latest_delete(engine: &Engine, collection: &str, id: i64) -> Result<Option<Value>, sqlx::Error> {
    let sql = format!(
        "SELECT row_to_json(x) FROM (SELECT r.item, {COLUMNS} FROM {FROM}
         WHERE r.collection = $1 AND r.id = $2 AND r.action = 'delete'
           AND NOT EXISTS (SELECT 1 FROM majan_revisions n WHERE n.collection = r.collection AND n.item = r.item AND n.id > r.id)) x"
    );
    let row: Option<sqlx::types::Json<Value>> = sqlx::query_scalar(sqlx::AssertSqlSafe(sql))
        .bind(collection)
        .bind(id)
        .fetch_optional(engine.pool())
        .await?;
    Ok(row.map(|j| j.0))
}
