//! Storage of saved views (`majan_bookmarks`). Who sees and manages a view,
//! and what a view may hold, are the rules in `majan_core::bookmark`; the SQL
//! narrows the rows and every row is checked against those rules again.

use majan_core::bookmark::{self, Owner, Scope, View, Viewer};
use majan_core::schema::Collection;
use serde_json::{Value, json};
use sqlx::Row;

use super::engine::Engine;
use crate::http::error;

pub struct Stored {
    pub id: i64,
    pub collection: String,
    pub name: String,
    pub owner: Owner,
    pub view: View,
}

impl Stored {
    pub fn to_json(&self, v: &Viewer) -> Value {
        json!({
            "id": self.id,
            "collection": self.collection,
            "name": self.name,
            "scope": self.owner.scope.as_str(),
            "role": self.owner.role,
            "view": self.view,
            "can_manage": bookmark::may_manage(&self.owner, v),
        })
    }
}

const COLUMNS: &str = "id, collection, name, scope, admin_id, role, tenant_id, view";

fn decode(row: &sqlx::postgres::PgRow) -> Result<Stored, sqlx::Error> {
    let scope: String = row.try_get("scope")?;
    let view: sqlx::types::Json<Value> = row.try_get("view")?;
    Ok(Stored {
        id: row.try_get("id")?,
        collection: row.try_get("collection")?,
        name: row.try_get("name")?,
        owner: Owner {
            scope: Scope::parse(&scope).ok_or_else(|| sqlx::Error::Decode("unknown view scope".into()))?,
            admin: row.try_get("admin_id")?,
            role: row.try_get("role")?,
            tenant: row.try_get("tenant_id")?,
        },
        // A view that no longer parses shows as empty rather than failing the list.
        view: serde_json::from_value(view.0).unwrap_or_default(),
    })
}

/// The SQL side of `bookmark::visible`; rows are checked again in Rust.
const VISIBLE: &str = "((scope = 'personal' AND admin_id = $1 AND tenant_id IS NOT DISTINCT FROM $2)
     OR (scope = 'role' AND role = $3 AND (tenant_id IS NULL OR tenant_id IS NOT DISTINCT FROM $2))
     OR (scope = 'everyone' AND (tenant_id IS NULL OR tenant_id IS NOT DISTINCT FROM $2)))";

/// The views `v` sees, of one collection or of all.
pub async fn visible(engine: &Engine, v: &Viewer, collection: Option<&str>) -> laravel::Result<Vec<Stored>> {
    let sql = format!(
        "SELECT {COLUMNS} FROM majan_bookmarks WHERE {VISIBLE} AND ($4::text IS NULL OR collection = $4)
         ORDER BY collection, CASE scope WHEN 'personal' THEN 0 WHEN 'role' THEN 1 ELSE 2 END, name, id"
    );
    let rows = sqlx::query(sqlx::AssertSqlSafe(sql))
        .bind(v.admin)
        .bind(v.tenant)
        .bind(&v.role)
        .bind(collection)
        .fetch_all(engine.pool())
        .await
        .map_err(error::database)?;
    let mut out = Vec::with_capacity(rows.len());
    for row in &rows {
        let b = decode(row).map_err(error::database)?;
        if bookmark::visible(&b.owner, v) {
            out.push(b);
        }
    }
    Ok(out)
}

/// One view by id, whoever it belongs to: callers decide with
/// `bookmark::visible` and `bookmark::may_manage`.
pub async fn by_id(engine: &Engine, id: i64) -> laravel::Result<Option<Stored>> {
    let sql = format!("SELECT {COLUMNS} FROM majan_bookmarks WHERE id = $1");
    let row = sqlx::query(sqlx::AssertSqlSafe(sql))
        .bind(id)
        .fetch_optional(engine.pool())
        .await
        .map_err(error::database)?;
    row.map(|r| decode(&r)).transpose().map_err(error::database)
}

pub async fn create(engine: &Engine, owner: &Owner, collection: &str, name: &str, view: &View) -> laravel::Result<i64> {
    if let Some(admin) = owner.admin {
        let count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM majan_bookmarks WHERE admin_id = $1")
            .bind(admin)
            .fetch_one(engine.pool())
            .await
            .map_err(error::database)?;
        if count >= bookmark::MAX_PER_OWNER {
            return Err(laravel::abort_with(
                422,
                format!("at most {} saved views each", bookmark::MAX_PER_OWNER),
            ));
        }
    }
    sqlx::query_scalar(
        "INSERT INTO majan_bookmarks (tenant_id, collection, name, scope, admin_id, role, view)
         VALUES ($1, $2, $3, $4, $5, $6, $7) RETURNING id",
    )
    .bind(owner.tenant)
    .bind(collection)
    .bind(name.trim())
    .bind(owner.scope.as_str())
    .bind(owner.admin)
    .bind(&owner.role)
    .bind(sqlx::types::Json(view))
    .fetch_one(engine.pool())
    .await
    .map_err(error::database)
}

pub async fn update(engine: &Engine, id: i64, name: &str, view: &View) -> laravel::Result<()> {
    sqlx::query("UPDATE majan_bookmarks SET name = $2, view = $3, updated_at = now() WHERE id = $1")
        .bind(id)
        .bind(name.trim())
        .bind(sqlx::types::Json(view))
        .execute(engine.pool())
        .await
        .map_err(error::database)?;
    Ok(())
}

pub async fn delete(engine: &Engine, id: i64) -> laravel::Result<()> {
    sqlx::query("DELETE FROM majan_bookmarks WHERE id = $1")
        .bind(id)
        .execute(engine.pool())
        .await
        .map_err(error::database)?;
    Ok(())
}

/// Inside a data-model edit: views follow renamed fields and drop what no
/// longer fits the changed collections; views of dropped collections go.
pub async fn follow_schema(
    tx: &mut sqlx::Transaction<'static, sqlx::Postgres>,
    renamed: &[(String, String, String)],
    upserted: &[Collection],
    deleted: &[String],
) -> Result<(), sqlx::Error> {
    for c in upserted {
        let rows = sqlx::query("SELECT id, view FROM majan_bookmarks WHERE collection = $1 FOR UPDATE")
            .bind(c.name.as_str())
            .fetch_all(&mut **tx)
            .await?;
        for row in rows {
            let id: i64 = row.try_get("id")?;
            let raw: sqlx::types::Json<Value> = row.try_get("view")?;
            let Ok(mut view) = serde_json::from_value::<View>(raw.0.clone()) else {
                continue;
            };
            for (_, from, to) in renamed.iter().filter(|(coll, ..)| coll == c.name.as_str()) {
                bookmark::follow_rename(&mut view, from, to);
            }
            bookmark::reconcile(c, &mut view);
            let new = serde_json::to_value(&view).unwrap_or(Value::Null);
            if new != raw.0 {
                sqlx::query("UPDATE majan_bookmarks SET view = $2, updated_at = now() WHERE id = $1")
                    .bind(id)
                    .bind(sqlx::types::Json(new))
                    .execute(&mut **tx)
                    .await?;
            }
        }
    }
    for name in deleted {
        sqlx::query("DELETE FROM majan_bookmarks WHERE collection = $1")
            .bind(name)
            .execute(&mut **tx)
            .await?;
    }
    Ok(())
}
