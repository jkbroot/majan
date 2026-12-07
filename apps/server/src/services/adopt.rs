//! Adopting tables of an existing database as collections
//! (`majan_core::introspect`): read the PostgreSQL catalog of one schema,
//! plan, and store the definitions under the schema lock. No DDL runs: the
//! tables stay as the application's migrations made them.

use majan_core::ddl::SchemaPlan;
use majan_core::introspect::{self, DbTable, Options, Plan};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::engine::{EditError, Engine};
use crate::http::error;

/// The whole description of one schema's tables, in one statement.
const TABLES_SQL: &str = r#"
SELECT COALESCE(json_agg(json_build_object(
  'schema', n.nspname,
  'name', c.relname,
  'columns', (
    SELECT COALESCE(json_agg(json_build_object(
      'name', a.attname,
      'udt', t.typname,
      'kind', t.typtype::text,
      'nullable', NOT a.attnotnull,
      'has_default', a.atthasdef OR a.attidentity <> '',
      'generated', a.attgenerated <> '',
      'max_length', CASE WHEN t.typname IN ('varchar', 'bpchar') AND a.atttypmod > 4 THEN a.atttypmod - 4 END
    ) ORDER BY a.attnum), '[]'::json)
    FROM pg_attribute a JOIN pg_type t ON t.oid = a.atttypid
    WHERE a.attrelid = c.oid AND a.attnum > 0 AND NOT a.attisdropped),
  'primary_key', (
    SELECT COALESCE(json_agg(a.attname ORDER BY k.ord), '[]'::json)
    FROM pg_constraint p
    CROSS JOIN LATERAL unnest(p.conkey) WITH ORDINALITY AS k(num, ord)
    JOIN pg_attribute a ON a.attrelid = c.oid AND a.attnum = k.num
    WHERE p.conrelid = c.oid AND p.contype = 'p'),
  'foreign_keys', (
    SELECT COALESCE(json_agg(json_build_object(
      'column', a.attname, 'ref_schema', fn.nspname, 'ref_table', fc.relname,
      'ref_column', fa.attname, 'on_delete', f.confdeltype::text)), '[]'::json)
    FROM pg_constraint f
    JOIN pg_attribute a ON a.attrelid = c.oid AND a.attnum = f.conkey[1]
    JOIN pg_class fc ON fc.oid = f.confrelid
    JOIN pg_namespace fn ON fn.oid = fc.relnamespace
    JOIN pg_attribute fa ON fa.attrelid = f.confrelid AND fa.attnum = f.confkey[1]
    WHERE f.conrelid = c.oid AND f.contype = 'f' AND cardinality(f.conkey) = 1),
  'unique', (
    SELECT COALESCE(json_agg(DISTINCT a.attname), '[]'::json)
    FROM pg_index i JOIN pg_attribute a ON a.attrelid = c.oid AND a.attnum = i.indkey[0]
    WHERE i.indrelid = c.oid AND i.indisunique AND NOT i.indisprimary
      AND i.indnatts = 1 AND i.indpred IS NULL AND i.indexprs IS NULL)
) ORDER BY c.relname), '[]'::json)
FROM pg_class c JOIN pg_namespace n ON n.oid = c.relnamespace
WHERE n.nspname = $1 AND c.relkind IN ('r', 'p') AND NOT c.relispartition
  AND has_table_privilege(c.oid, 'SELECT')
"#;

/// Schemas with tables that could be adopted: not PostgreSQL's own, not
/// Majan's (its search path and tenant schemas).
const SCHEMAS_SQL: &str = r#"
SELECT COALESCE(json_agg(json_build_object('name', s.name, 'tables', s.tables) ORDER BY s.name), '[]'::json)
FROM (
  SELECT n.nspname AS name, count(c.oid) AS tables
  FROM pg_namespace n
  LEFT JOIN pg_class c ON c.relnamespace = n.oid AND c.relkind IN ('r', 'p') AND NOT c.relispartition
  WHERE n.nspname NOT IN ('pg_catalog', 'information_schema', 'pg_toast')
    AND n.nspname NOT LIKE 'pg\_%'
    AND n.nspname NOT LIKE 'majan\_tenant\_%'
    AND n.nspname <> ALL (current_schemas(false))
    AND has_schema_privilege(n.oid, 'USAGE')
  GROUP BY n.nspname
) s
"#;

#[derive(Debug, Serialize)]
pub struct SchemaInfo {
    pub name: String,
    pub tables: i64,
}

/// What to adopt: a schema and the options of `introspect::plan`.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Request {
    pub schema: String,
    #[serde(default)]
    pub tables: Vec<String>,
    #[serde(default)]
    pub names: std::collections::BTreeMap<String, String>,
    /// Secret-looking columns to adopt anyway, as `table.column`.
    #[serde(default)]
    pub columns: Vec<String>,
}

impl Request {
    fn options(&self) -> Options {
        Options {
            tables: self.tables.clone(),
            names: self.names.clone(),
            columns: self.columns.clone(),
        }
    }
}

/// Adoption serves single-tenant installs only (adopted tables have no tenant column).
fn single_tenant() -> laravel::Result<()> {
    if super::tenancy::shared() {
        return Err(laravel::abort_with(
            422,
            "adopting tables needs a single-tenant install: adopted tables have no tenant column",
        ));
    }
    Ok(())
}

pub async fn schemas(engine: &Engine) -> laravel::Result<Vec<SchemaInfo>> {
    single_tenant()?;
    let v: sqlx::types::Json<Vec<Value>> = sqlx::query_scalar(SCHEMAS_SQL)
        .fetch_one(engine.pool())
        .await
        .map_err(error::database)?;
    Ok(v.0
        .into_iter()
        .filter_map(|s| {
            Some(SchemaInfo {
                name: s.get("name")?.as_str()?.to_owned(),
                tables: s.get("tables")?.as_i64()?,
            })
        })
        .collect())
}

/// The tables of a schema the server may adopt (not its own schemas).
async fn tables(engine: &Engine, schema: &str) -> laravel::Result<Vec<DbTable>> {
    majan_core::ident::Ident::parse(schema).map_err(error::core)?;
    if !schemas(engine).await?.iter().any(|s| s.name == schema) {
        return Err(laravel::abort_with(
            422,
            "this schema cannot be adopted: it is missing, not readable, or Majan's own (install Majan in its own schema)",
        ));
    }
    let v: sqlx::types::Json<Vec<DbTable>> = sqlx::query_scalar(TABLES_SQL)
        .bind(schema)
        .fetch_one(engine.pool())
        .await
        .map_err(error::database)?;
    Ok(v.0)
}

/// What adopting would do, without storing anything.
pub async fn preview(engine: &Engine, req: &Request) -> laravel::Result<Plan> {
    let found = tables(engine, &req.schema).await?;
    let catalog = super::schema::catalog(engine).await?;
    introspect::plan(&found, &catalog, &req.options()).map_err(error::core)
}

/// Adopts (or refreshes) the tables in one schema-locked transaction.
pub async fn apply(engine: &Engine, req: &Request) -> laravel::Result<Plan> {
    let found = tables(engine, &req.schema).await?;
    let opts = req.options();
    let mut report = None;
    engine
        .edit(|cat| {
            let p = introspect::plan(&found, cat, &opts)?;
            let plan = SchemaPlan {
                upsert: p.upsert.clone(),
                adopt: true,
                ..Default::default()
            };
            report = Some(p);
            Ok(plan)
        })
        .await
        .map_err(|e| match e {
            EditError::Plan(e) => error::core(e),
            EditError::Apply(e) => error::port(e),
        })?;
    Ok(report.unwrap_or_default())
}
