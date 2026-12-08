//! Storage of item comments (`majan_comments`). The rules live in
//! `majan_core::collab`; `DataService` decides who may read and write them.

use serde_json::Value;

use super::engine::Engine;

const COLUMNS: &str = "c.id, c.author_id AS author, a.name AS author_name, c.body, c.mentions,
     extract(epoch FROM c.created_at)::bigint AS created_at, extract(epoch FROM c.edited_at)::bigint AS edited_at";
const FROM: &str = "majan_comments c LEFT JOIN majan_admins a ON a.id = c.author_id";
const SCOPE: &str = "c.collection = $1 AND c.item = $2";

/// Comments shown per item, newest last.
pub const LIST_LIMIT: i64 = 500;

pub async fn list(engine: &Engine, collection: &str, item: i64) -> Result<Vec<Value>, sqlx::Error> {
    let sql = format!(
        "SELECT COALESCE(json_agg(x ORDER BY x.id), '[]'::json) FROM
         (SELECT {COLUMNS} FROM {FROM} WHERE {SCOPE} ORDER BY c.id DESC LIMIT {LIST_LIMIT}) x"
    );
    let rows: sqlx::types::Json<Vec<Value>> = sqlx::query_scalar(sqlx::AssertSqlSafe(sql))
        .bind(collection)
        .bind(item)
        .fetch_one(engine.pool())
        .await?;
    Ok(rows.0)
}

pub async fn find(engine: &Engine, collection: &str, item: i64, id: i64) -> Result<Option<Value>, sqlx::Error> {
    let sql = format!("SELECT row_to_json(x) FROM (SELECT {COLUMNS} FROM {FROM} WHERE {SCOPE} AND c.id = $3) x");
    let row: Option<sqlx::types::Json<Value>> = sqlx::query_scalar(sqlx::AssertSqlSafe(sql))
        .bind(collection)
        .bind(item)
        .bind(id)
        .fetch_optional(engine.pool())
        .await?;
    Ok(row.map(|j| j.0))
}

pub struct NewComment<'a> {
    pub collection: &'a str,
    pub item: i64,
    pub author: i64,
    pub body: &'a str,
    pub mentions: &'a [i64],
}

pub async fn create(engine: &Engine, c: NewComment<'_>) -> Result<i64, sqlx::Error> {
    sqlx::query_scalar(
        "INSERT INTO majan_comments (collection, item, author_id, body, mentions)
         VALUES ($1, $2, $3, $4, $5) RETURNING id",
    )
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
    collection: &str,
    item: i64,
    id: i64,
    author: i64,
    body: &str,
) -> Result<bool, sqlx::Error> {
    let done = sqlx::query(
        "UPDATE majan_comments c SET body = $5, edited_at = now(), updated_at = now()
         WHERE c.collection = $1 AND c.item = $2 AND c.id = $3 AND c.author_id = $4",
    )
    .bind(collection)
    .bind(item)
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
    collection: &str,
    item: i64,
    id: i64,
    author: Option<i64>,
) -> Result<bool, sqlx::Error> {
    let done = sqlx::query(
        "DELETE FROM majan_comments c
         WHERE c.collection = $1 AND c.item = $2 AND c.id = $3
           AND ($4::bigint IS NULL OR c.author_id = $4)",
    )
    .bind(collection)
    .bind(item)
    .bind(id)
    .bind(author)
    .execute(engine.pool())
    .await?;
    Ok(done.rows_affected() == 1)
}

/// Every comment of a deleted item goes with it.
pub async fn delete_item(engine: &Engine, collection: &str, item: i64) -> Result<(), sqlx::Error> {
    sqlx::query("DELETE FROM majan_comments WHERE collection = $1 AND item = $2")
        .bind(collection)
        .bind(item)
        .execute(engine.pool())
        .await?;
    Ok(())
}

pub async fn count(engine: &Engine, collection: &str, item: i64) -> Result<i64, sqlx::Error> {
    sqlx::query_scalar("SELECT COUNT(*) FROM majan_comments WHERE collection = $1 AND item = $2")
        .bind(collection)
        .bind(item)
        .fetch_one(engine.pool())
        .await
}
