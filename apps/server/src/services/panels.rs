//! Storage of app panels (`majan_panels`) and what one app user sees of them.
//! The rules (checks, renames, what a viewer sees) live in `majan_core::panel`.

use std::collections::BTreeMap;

use majan_core::ddl::Catalog;
use majan_core::panel::{self, Grant, Panel};
use majan_core::permission::Principal;
use majan_core::schema::Collection;
use serde_json::Value;
use sqlx::Row;

use super::data::DataService;
use super::engine::Engine;
use crate::http::error;
use crate::http::handlers::items::user_principal;
use crate::models::User;

/// A stored panel that no longer parses shows as empty rather than failing.
fn decode(key: &str, raw: Value) -> Panel {
    serde_json::from_value(raw).unwrap_or_else(|e| {
        tracing::error!(panel = key, error = %e, "stored panel does not parse");
        Panel::default()
    })
}

pub struct Stored {
    pub key: String,
    pub panel: Panel,
    pub version: i64,
}

pub async fn list(engine: &Engine) -> laravel::Result<Vec<Stored>> {
    let rows = sqlx::query("SELECT key, definition, version FROM majan_panels ORDER BY key")
        .fetch_all(engine.pool())
        .await
        .map_err(error::database)?;
    rows.into_iter()
        .map(|r| {
            let key: String = r.try_get("key")?;
            let raw: sqlx::types::Json<Value> = r.try_get("definition")?;
            Ok(Stored {
                panel: decode(&key, raw.0),
                version: r.try_get("version")?,
                key,
            })
        })
        .collect::<Result<_, sqlx::Error>>()
        .map_err(error::database)
}

pub async fn find(engine: &Engine, key: &str) -> laravel::Result<Option<Stored>> {
    let row = sqlx::query("SELECT definition, version FROM majan_panels WHERE key = $1")
        .bind(key)
        .fetch_optional(engine.pool())
        .await
        .map_err(error::database)?;
    row.map(|r| {
        let raw: sqlx::types::Json<Value> = r.try_get("definition")?;
        Ok(Stored {
            key: key.to_owned(),
            panel: decode(key, raw.0),
            version: r.try_get("version")?,
        })
    })
    .transpose()
    .map_err(error::database)
}

/// Saves a checked panel. With `expected` the save only lands when the stored
/// version still matches (two builders never overwrite each other silently);
/// without it the save only creates, never overwriting a panel with that key.
pub async fn save(engine: &Engine, key: &str, p: &Panel, expected: Option<i64>, admin: i64) -> laravel::Result<i64> {
    let version: Option<i64> = sqlx::query_scalar(
        "INSERT INTO majan_panels (key, definition, updated_by) VALUES ($1, $2, $3)
         ON CONFLICT (key) DO UPDATE SET definition = EXCLUDED.definition, updated_by = EXCLUDED.updated_by,
             version = majan_panels.version + 1, updated_at = now()
         WHERE majan_panels.version = $4
         RETURNING version",
    )
    .bind(key)
    .bind(sqlx::types::Json(p))
    .bind(admin)
    .bind(expected)
    .fetch_optional(engine.pool())
    .await
    .map_err(error::database)?;
    version.ok_or_else(|| match expected {
        None => laravel::abort_with(409, "a panel with this key already exists"),
        Some(_) => laravel::abort_with(409, "the panel was changed by someone else; reload it"),
    })
}

pub async fn delete(engine: &Engine, key: &str) -> laravel::Result<bool> {
    let n = sqlx::query("DELETE FROM majan_panels WHERE key = $1")
        .bind(key)
        .execute(engine.pool())
        .await
        .map_err(error::database)?
        .rows_affected();
    Ok(n > 0)
}

/// The catalog as panels see it: user collections plus the files table.
pub fn with_files(list: Vec<Collection>) -> Catalog {
    list.into_iter()
        .map(|c| (c.name.to_string(), c))
        .chain(std::iter::once((
            majan_core::schema::FILES.to_owned(),
            majan_core::schema::files_collection(),
        )))
        .collect()
}

/// Inside a data-model edit: panels follow renamed fields and drop what no
/// longer fits the new catalog (read after the edit, in the same transaction).
pub async fn follow_schema(
    tx: &mut sqlx::Transaction<'static, sqlx::Postgres>,
    renamed: &[(String, String, String)],
    upserted: &[Collection],
    deleted: &[String],
) -> Result<(), sqlx::Error> {
    if renamed.is_empty() && upserted.is_empty() && deleted.is_empty() {
        return Ok(());
    }
    let rows = sqlx::query("SELECT key, definition FROM majan_panels ORDER BY key FOR UPDATE")
        .fetch_all(&mut **tx)
        .await?;
    if rows.is_empty() {
        return Ok(());
    }
    let defs: Vec<sqlx::types::Json<Collection>> = sqlx::query_scalar("SELECT definition FROM majan_collections")
        .fetch_all(&mut **tx)
        .await?;
    let catalog = with_files(defs.into_iter().map(|j| j.0).collect());
    for row in rows {
        let key: String = row.try_get("key")?;
        let raw: sqlx::types::Json<Value> = row.try_get("definition")?;
        let Ok(mut p) = serde_json::from_value::<Panel>(raw.0.clone()) else {
            continue;
        };
        for (collection, from, to) in renamed {
            panel::follow_rename(&mut p, collection, from, to);
        }
        panel::reconcile(&mut p, &catalog);
        let new = serde_json::to_value(&p).unwrap_or(Value::Null);
        if new != raw.0 {
            sqlx::query(
                "UPDATE majan_panels SET definition = $2, version = version + 1, updated_at = now() WHERE key = $1",
            )
            .bind(&key)
            .bind(sqlx::types::Json(new))
            .execute(&mut **tx)
            .await?;
        }
    }
    Ok(())
}

/// An app user looking at panels: their role chain, whether their policies
/// grant panel access, and what they may do in each collection.
pub struct Viewer<'a> {
    pub data: DataService<'a>,
    pub roles: Vec<String>,
    pub panel_access: bool,
    pub catalog: Catalog,
    pub grants: BTreeMap<String, Grant>,
}

impl<'a> Viewer<'a> {
    /// Resolved again on every request, so policy guard-rails (IP allowlist,
    /// hours) and role changes apply at once. Without the client address,
    /// IP-bound policies do not apply (deny).
    pub async fn load(
        engine: &'a Engine,
        user: &User,
        ip: Option<&str>,
        locale: Option<String>,
    ) -> laravel::Result<Viewer<'a>> {
        let principal: Principal = user_principal(user);
        let access = super::access::resolve(engine, &principal, ip).await?;
        let all = super::access::load_roles(engine, "app").await?;
        let roles = match majan_core::access::role_chain(&all, &user.role) {
            Ok(chain) => chain.into_iter().map(|r| r.name.clone()).collect(),
            Err(_) => vec![user.role.clone()],
        };
        let data = DataService {
            engine,
            principal,
            ip: ip.map(str::to_owned),
            locale,
            depth: 0,
        };
        let (catalog, grants) = data.panel_grants().await?;
        Ok(Viewer {
            data,
            roles,
            panel_access: access.panel,
            catalog,
            grants,
        })
    }

    pub fn may_enter(&self, p: &Panel) -> bool {
        panel::may_enter(p, &self.roles, self.panel_access)
    }

    /// The panel `key` as this viewer sees it; 404 when it does not exist or
    /// the viewer may not enter it (the two look the same from outside).
    pub async fn open(&self, key: &str) -> laravel::Result<Panel> {
        let stored = find(self.data.engine, key)
            .await?
            .ok_or_else(|| laravel::abort_with(404, "no such panel"))?;
        if !self.may_enter(&stored.panel) {
            laravel::abort!(404, "no such panel");
        }
        Ok(panel::for_viewer(
            &stored.panel,
            &self.catalog,
            &self.grants,
            &self.roles,
        ))
    }
}
