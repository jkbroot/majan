//! Installed plugins: storage, references and runs.
//!
//! A plugin operation runs in the flow script sandbox with only its
//! validated input; it never reads data, the run context or secrets.
//! Panel extensions run only in sandboxed frames (`panel_extensions`).

use majan_core::endpoint::Handler;
use majan_core::flow::Operation;
use majan_core::panel_ext;
use majan_core::plugin::Plugin;
use serde_json::{Value, json};
use sqlx::Row;

use super::engine::Engine;

fn db(e: sqlx::Error) -> laravel::Error {
    laravel::Error::msg(e.to_string())
}

#[derive(Debug, Clone)]
pub struct Installed {
    pub plugin: Plugin,
    pub enabled: bool,
}

impl Installed {
    pub fn to_json(&self) -> Value {
        json!({ "plugin": self.plugin, "enabled": self.enabled })
    }
}

pub async fn list(engine: &Engine) -> laravel::Result<Vec<Installed>> {
    let rows = sqlx::query("SELECT definition, enabled FROM majan_plugins ORDER BY id")
        .fetch_all(engine.pool())
        .await
        .map_err(db)?;
    rows.into_iter()
        .map(|r| {
            let def: sqlx::types::Json<Plugin> = r.try_get("definition").map_err(db)?;
            Ok(Installed {
                plugin: def.0,
                enabled: r.try_get("enabled").map_err(db)?,
            })
        })
        .collect()
}

pub async fn load(engine: &Engine, id: &str) -> laravel::Result<Option<Installed>> {
    let row = sqlx::query("SELECT definition, enabled FROM majan_plugins WHERE id = $1")
        .bind(id)
        .fetch_optional(engine.pool())
        .await
        .map_err(db)?;
    match row {
        Some(r) => {
            let def: sqlx::types::Json<Plugin> = r.try_get("definition").map_err(db)?;
            Ok(Some(Installed {
                plugin: def.0,
                enabled: r.try_get("enabled").map_err(db)?,
            }))
        }
        None => Ok(None),
    }
}

/// Uses of the plugin's panel entries in the data model, read in `tx`.
async fn panel_uses_in(
    tx: &mut sqlx::Transaction<'static, sqlx::Postgres>,
    id: &str,
) -> laravel::Result<Vec<panel_ext::Use>> {
    let rows: Vec<sqlx::types::Json<majan_core::schema::Collection>> =
        sqlx::query_scalar("SELECT definition FROM majan_collections ORDER BY name")
            .fetch_all(&mut **tx)
            .await
            .map_err(db)?;
    Ok(rows
        .iter()
        .flat_map(|c| panel_ext::uses(&c.0))
        .filter(|u| u.reference().plugin == id)
        .collect())
}

/// A transaction holding the data-model lock, so no field or layout starts
/// using a plugin's panel entry while it is upgraded or removed.
async fn locked(engine: &Engine) -> laravel::Result<sqlx::Transaction<'static, sqlx::Postgres>> {
    let mut tx = engine.pool().begin().await.map_err(db)?;
    super::engine::lock_schema(&mut tx)
        .await
        .map_err(|e| laravel::Error::msg(e.to_string()))?;
    Ok(tx)
}

/// Installs or upgrades a plugin (validated first). Keeps its enabled state.
pub async fn save(engine: &Engine, plugin: &Plugin) -> laravel::Result<()> {
    plugin.validate().map_err(crate::http::error::core)?;
    // An upgrade must keep the operations flows and endpoints still use.
    for (_, op) in operation_references(engine, &plugin.id).await? {
        if !plugin.operations.contains_key(&op) {
            return Err(laravel::abort_with(
                422,
                format!("operation `{op}` is still used; keep it or remove its uses first"),
            ));
        }
    }
    let mut tx = locked(engine).await?;
    // ...and the panel entries fields and layouts use, still fitting them.
    for u in panel_uses_in(&mut tx, &plugin.id).await? {
        panel_ext::check_use(&u, plugin.panel.as_ref())
            .map_err(|e| laravel::abort_with(422, format!("{e}; keep it or remove its uses first")))?;
    }
    sqlx::query(
        "INSERT INTO majan_plugins (id, version, definition, created_at, updated_at) VALUES ($1, $2, $3, now(), now())
         ON CONFLICT (id) DO UPDATE SET version = $2, definition = $3, updated_at = now()",
    )
    .bind(&plugin.id)
    .bind(&plugin.version)
    .bind(sqlx::types::Json(plugin))
    .execute(&mut *tx)
    .await
    .map_err(db)?;
    tx.commit().await.map_err(db)?;
    Ok(())
}

pub async fn set_enabled(engine: &Engine, id: &str, enabled: bool) -> laravel::Result<bool> {
    let done = sqlx::query("UPDATE majan_plugins SET enabled = $2, updated_at = now() WHERE id = $1")
        .bind(id)
        .bind(enabled)
        .execute(engine.pool())
        .await
        .map_err(db)?;
    Ok(done.rows_affected() == 1)
}

/// Removes a plugin no flow, endpoint, field or collection layout uses.
/// Disabling stays allowed: the panel falls back to its own editors.
pub async fn delete(engine: &Engine, id: &str) -> laravel::Result<bool> {
    let mut tx = locked(engine).await?;
    let mut used = operation_references(engine, id).await?;
    used.extend(panel_uses_in(&mut tx, id).await?.iter().map(describe));
    if !used.is_empty() {
        let names: Vec<String> = used.into_iter().map(|(who, op)| format!("{who} ({op})")).collect();
        return Err(laravel::abort_with(
            409,
            format!("the plugin is used by {}", names.join(", ")),
        ));
    }
    let done = sqlx::query("DELETE FROM majan_plugins WHERE id = $1")
        .bind(id)
        .execute(&mut *tx)
        .await
        .map_err(db)?;
    tx.commit().await.map_err(db)?;
    Ok(done.rows_affected() == 1)
}

/// `(user, what)` for a panel use: `("field:posts.rating", "interface:stars")`.
fn describe(u: &panel_ext::Use) -> (String, String) {
    (u.by(), format!("{}:{}", u.kind().as_str(), u.reference().name))
}

/// `(user, what)` pairs: flows (`flow:key`) and endpoints (`endpoint:key`)
/// with the operation they run, fields (`field:collection.field`) and
/// collection layouts (`layout:collection`) with the panel entry they use
/// (`interface:name`, `layout:name`).
pub async fn references(engine: &Engine, id: &str) -> laravel::Result<Vec<(String, String)>> {
    let mut out = operation_references(engine, id).await?;
    out.extend(super::panel_extensions::uses_of(engine, id).await?.iter().map(describe));
    Ok(out)
}

/// `(user, operation)` pairs: flows (`flow:key`) and endpoints (`endpoint:key`) using the plugin.
pub async fn operation_references(engine: &Engine, id: &str) -> laravel::Result<Vec<(String, String)>> {
    let mut out = Vec::new();
    for rec in super::flows::load_all(engine).await? {
        for node in rec.flow.nodes.values() {
            if let Operation::Plugin { plugin, operation, .. } = &node.operation
                && plugin == id
            {
                out.push((format!("flow:{}", rec.flow.id), operation.clone()));
            }
        }
    }
    for e in super::endpoints::load_all(engine).await? {
        if let Handler::Plugin { plugin, operation } = &e.handler
            && plugin == id
        {
            out.push((format!("endpoint:{}", e.id), operation.clone()));
        }
    }
    Ok(out)
}

/// Checks a reference when a flow or endpoint is saved.
pub async fn require_operation(engine: &Engine, plugin: &str, operation: &str) -> laravel::Result<()> {
    majan_core::plugin::check_reference(plugin, operation).map_err(crate::http::error::core)?;
    let installed = load(engine, plugin)
        .await?
        .ok_or_else(|| laravel::abort_with(422, format!("plugin `{plugin}` is not installed")))?;
    installed
        .plugin
        .operation(operation)
        .map_err(crate::http::error::core)?;
    Ok(())
}

/// Runs an operation with `raw` input (checked against its contract).
/// Missing or disabled plugins fail clearly: runs are durable and may
/// outlive an uninstall.
pub async fn run(engine: &Engine, plugin: &str, operation: &str, raw: &Value) -> laravel::Result<Value> {
    let installed = load(engine, plugin)
        .await?
        .ok_or_else(|| laravel::abort_with(422, format!("plugin `{plugin}` is not installed")))?;
    if !installed.enabled {
        return Err(laravel::abort_with(422, format!("plugin `{plugin}` is disabled")));
    }
    let op = installed
        .plugin
        .operation(operation)
        .map_err(crate::http::error::core)?;
    let country = crate::http::handlers::users::default_country().await?;
    let input = op.check_input(raw, &country).map_err(crate::http::error::core)?;
    super::flows::run_script(&op.source, &Value::Object(input), op.timeout_ms).await
}
