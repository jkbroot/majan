//! Storage of item comments (`majan_comments`). The rules live in
//! `majan_core::collab`; `DataService` decides who may read and write them.
//! `tenant` is the row's tenant (`None` in a single install), as for
//! revisions, and every query is bound to it: with a schema per tenant the
//! same item id exists in every tenant.

use serde_json::Value;

use super::engine::Engine;

const COLUMNS: &str = "c.id, c.author_id AS author, a.name AS author_name, c.body, c.mentions,
     extract(epoch FROM c.created_at)::bigint AS created_at, extract(epoch FROM c.edited_at)::bigint AS edited_at";
const FROM: &str = "majan_comments c LEFT JOIN majan_admins a ON a.id = c.author_id";
const SCOPE: &str = "c.collection = $1 AND c.item = $2 AND c.tenant_id IS NOT DISTINCT FROM $3";

/// Comments shown per item, newest last.
pub const LIST_LIMIT: i64 = 500;

pub async fn list(
    engine: &Engine,
    tenant: Option<i64>,
    collection: &str,
    item: i64,
) -> Result<Vec<Value>, sqlx::Error> {
    let sql = format!(
        "SELECT COALESCE(json_agg(x ORDER BY x.id), '[]'::json) FROM
         (SELECT {COLUMNS} FROM {FROM} WHERE {SCOPE} ORDER BY c.id DESC LIMIT {LIST_LIMIT}) x"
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
    id: i64,
) -> Result<Option<Value>, sqlx::Error> {
    let sql = format!("SELECT row_to_json(x) FROM (SELECT {COLUMNS} FROM {FROM} WHERE {SCOPE} AND c.id = $4) x");
    let row: Option<sqlx::types::Json<Value>> = sqlx::query_scalar(sqlx::AssertSqlSafe(sql))
        .bind(collection)
        .bind(item)
        .bind(tenant)
        .bind(id)
        .fetch_optional(engine.pool())
        .await?;
    Ok(row.map(|j| j.0))
}

pub struct NewComment<'a> {
    pub tenant: Option<i64>,
    pub collection: &'a str,
    pub item: i64,
    pub author: i64,
    pub body: &'a str,
    pub mentions: &'a [i64],
}

pub async fn create(engine: &Engine, c: NewComment<'_>) -> Result<i64, sqlx::Error> {
    sqlx::query_scalar(
        "INSERT INTO majan_comments (tenant_id, collection, item, author_id, body, mentions)
         VALUES ($1, $2, $3, $4, $5, $6) RETURNING id",
    )
    .bind(c.tenant)
    .bind(c.collection)
    .bind(c.item)
    .bind(c.author)
    .bind(c.body)
    .bind(c.mentions)
    .fetch_one(engine.pool())
    .await
}

/// Changes the body of the author's own comment; `false` when there is none.
pub async fn edit(
    engine: &Engine,
    tenant: Option<i64>,
    collection: &str,
    item: i64,
    id: i64,
    author: i64,
    body: &str,
) -> Result<bool, sqlx::Error> {
    let done = sqlx::query(
        "UPDATE majan_comments c SET body = $6, edited_at = now(), updated_at = now()
         WHERE c.collection = $1 AND c.item = $2 AND c.tenant_id IS NOT DISTINCT FROM $3 AND c.id = $4 AND c.author_id = $5",
    )
    .bind(collection)
    .bind(item)
    .bind(tenant)
    .bind(id)
    .bind(author)
    .bind(body)
    .execute(engine.pool())
    .await?;
    Ok(done.rows_affected() == 1)
}

/// Deletes one comment; `author` limits it to the author's own.
pub async fn delete(
    engine: &Engine,
    tenant: Option<i64>,
    collection: &str,
    item: i64,
    id: i64,
    author: Option<i64>,
) -> Result<bool, sqlx::Error> {
    let done = sqlx::query(
        "DELETE FROM majan_comments c
         WHERE c.collection = $1 AND c.item = $2 AND c.tenant_id IS NOT DISTINCT FROM $3 AND c.id = $4
           AND ($5::bigint IS NULL OR c.author_id = $5)",
    )
    .bind(collection)
    .bind(item)
    .bind(tenant)
    .bind(id)
    .bind(author)
    .execute(engine.pool())
    .await?;
    Ok(done.rows_affected() == 1)
}

/// Every comment of a deleted item goes with it.
pub async fn delete_item(engine: &Engine, tenant: Option<i64>, collection: &str, item: i64) -> Result<(), sqlx::Error> {
    sqlx::query("DELETE FROM majan_comments WHERE collection = $1 AND item = $2 AND tenant_id IS NOT DISTINCT FROM $3")
        .bind(collection)
        .bind(item)
        .bind(tenant)
        .execute(engine.pool())
        .await?;
    Ok(())
}

pub async fn count(engine: &Engine, tenant: Option<i64>, collection: &str, item: i64) -> Result<i64, sqlx::Error> {
    sqlx::query_scalar(
        "SELECT COUNT(*) FROM majan_comments WHERE collection = $1 AND item = $2 AND tenant_id IS NOT DISTINCT FROM $3",
    )
    .bind(collection)
    .bind(item)
    .bind(tenant)
    .fetch_one(engine.pool())
    .await
}
