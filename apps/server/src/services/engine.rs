//! SQLx adapter implementing the core ports for PostgreSQL.
//!
//! The dynamic data engine runs compiled, parameterised SQL produced by
//! `majan_core::query`. It owns its own pool so it does not depend on
//! framework internals (smaller upgrade surface).

use majan_core::ddl::SchemaPlan;
use majan_core::dialect::Postgres;
use majan_core::ports::{AuditEntry, AuditLog, PortResult, RecordExecutor, SchemaRepository};
use majan_core::query::Compiled;
use majan_core::schema::Collection;
use laravel::container::singleton;
use serde_json::Value;
use sqlx::postgres::{PgPool, PgPoolOptions};
use sqlx::{AssertSqlSafe, Postgres as Pg};

#[derive(Clone)]
pub struct Engine {
    pool: PgPool,
    /// Which principal family the rules belong to: "panel" or "app".
    pub dialect: Postgres,
}

static SHARED: std::sync::OnceLock<Engine> = std::sync::OnceLock::new();

/// The process-wide engine (one pool), for code outside the container such as guards.
pub fn shared() -> laravel::Result<&'static Engine> {
    if let Some(e) = SHARED.get() {
        return Ok(e);
    }
    let url = std::env::var("DATABASE_URL").map_err(|_| laravel::Error::msg("DATABASE_URL is not set"))?;
    let pool = PgPoolOptions::new()
        .max_connections(20)
        .connect_lazy(&url)
        .map_err(|e| laravel::Error::msg(format!("database: {e}")))?;
    Ok(SHARED.get_or_init(|| Engine { pool, dialect: Postgres }))
}

#[singleton]
async fn engine() -> laravel::Result<Engine> {
    let e = shared()?.clone();
    // Search SQL names the schema of Majan's functions: the one it is installed in.
    if let Ok(Some(schema)) = sqlx::query_scalar::<_, Option<String>>("SELECT current_schema()")
        .fetch_one(&e.pool)
        .await
    {
        let _ = majan_core::search::set_function_schema(&schema);
    }
    Ok(e)
}

type Q<'q> = sqlx::query::Query<'q, Pg, sqlx::postgres::PgArguments>;

fn bind_all<'q>(mut q: Q<'q>, binds: &'q [Value]) -> Q<'q> {
    // A parameter's type follows its value (bigint or text for numbers, text
    // for null, bigint[] or jsonb for lists), so the same SQL can run with
    // different types. A cached prepared statement keeps the types of its first
    // use and would then receive values in the wrong format: never cache these.
    q = q.persistent(false);
    for v in binds {
        q = match v {
            Value::Null => q.bind(None::<String>),
            Value::Bool(b) => q.bind(*b),
            Value::Number(n) if n.is_i64() => q.bind(n.as_i64()),
            // Non-integers are bound as text and cast by the typed placeholder:
            // exact for money (no float rounding) and unambiguous for the driver.
            Value::Number(n) => q.bind(n.to_string()),
            Value::String(s) => q.bind(s.as_str()),
            // Id lists for `= ANY(CAST($n AS bigint[]))` (m2m links).
            Value::Array(a) if a.iter().all(|v| v.as_i64().is_some()) => {
                q.bind(a.iter().filter_map(Value::as_i64).collect::<Vec<i64>>())
            }
            other => q.bind(sqlx::types::Json(other)),
        };
    }
    q
}

/// Opens a transaction scoped for Row-Level Security, or `None` in single
/// installs. Settings are `SET LOCAL`, so they end with the transaction and
/// never leak to the next user of the pooled connection.
async fn tenant_tx(pool: &PgPool) -> PortResult<Option<sqlx::Transaction<'static, Pg>>> {
    if !super::tenancy::shared() {
        return Ok(None);
    }
    let (tenant, bypass) = match super::tenancy::scope() {
        Some(super::tenancy::Scope::Tenant(t)) => (t.to_string(), "off"),
        Some(super::tenancy::Scope::Platform) => (String::new(), "on"),
        // No scope: RLS shows nothing and refuses writes.
        None => (String::new(), "off"),
    };
    let role = std::env::var("MAJAN_RLS_ROLE").unwrap_or_else(|_| "majan_app".into());
    let mut tx = pool.begin().await?;
    sqlx::query("SELECT set_config('majan.tenant_id', $1, true), set_config('majan.rls_bypass', $2, true)")
        .bind(&tenant)
        .bind(bypass)
        .execute(&mut *tx)
        .await?;
    // Schema per tenant: the tenant's tables come first; system tables resolve
    // to `public`. Without a tenant only `public` is visible.
    if super::tenancy::per_schema() {
        let path = match super::tenancy::scope() {
            Some(super::tenancy::Scope::Tenant(t)) => format!("\"{}\", public", majan_core::tenancy::schema_name(t)),
            _ => "public".to_owned(),
        };
        sqlx::query("SELECT set_config('search_path', $1, true)").bind(&path).execute(&mut *tx).await?;
    }
    // Superusers bypass RLS, so data queries run as a plain role.
    if !role.is_empty() {
        sqlx::query("SELECT set_config('role', $1, true)").bind(&role).execute(&mut *tx).await?;
    }
    Ok(Some(tx))
}

impl RecordExecutor for Engine {
    async fn fetch_json(&self, c: &Compiled) -> PortResult<Value> {
        let q = bind_all(sqlx::query(AssertSqlSafe(c.sql.clone())), &c.binds);
        let row = match tenant_tx(&self.pool).await? {
            Some(mut tx) => {
                let row = q.fetch_one(&mut *tx).await?;
                tx.commit().await?;
                row
            }
            None => q.fetch_one(&self.pool).await?,
        };
        Ok(sqlx::Row::try_get::<sqlx::types::Json<Value>, _>(&row, 0)?.0)
    }

    async fn execute(&self, c: &Compiled) -> PortResult<u64> {
        let q = bind_all(sqlx::query(AssertSqlSafe(c.sql.clone())), &c.binds);
        Ok(match tenant_tx(&self.pool).await? {
            Some(mut tx) => {
                let n = q.execute(&mut *tx).await?.rows_affected();
                tx.commit().await?;
                n
            }
            None => q.execute(&self.pool).await?.rows_affected(),
        })
    }
}

impl SchemaRepository for Engine {
    async fn list(&self) -> PortResult<Vec<Collection>> {
        let rows: Vec<sqlx::types::Json<Collection>> =
            sqlx::query_scalar("SELECT definition FROM majan_collections ORDER BY name").fetch_all(&self.pool).await?;
        Ok(rows.into_iter().map(|j| j.0).collect())
    }

    async fn find(&self, name: &str) -> PortResult<Option<Collection>> {
        let row: Option<sqlx::types::Json<Collection>> =
            sqlx::query_scalar("SELECT definition FROM majan_collections WHERE name = $1")
                .bind(name)
                .fetch_optional(&self.pool)
                .await?;
        Ok(row.map(|j| j.0))
    }
}

/// Advisory lock key that serializes data-model edits across all server processes.
const SCHEMA_LOCK: i64 = 0x6173_6173_5f73_6368;

/// Waits for other data-model edits to finish; released when `tx` ends.
pub(crate) async fn lock_schema(tx: &mut sqlx::Transaction<'static, Pg>) -> PortResult<()> {
    sqlx::query("SELECT pg_advisory_xact_lock($1)").bind(SCHEMA_LOCK).execute(&mut **tx).await?;
    Ok(())
}

/// Why a data-model edit did not land.
pub enum EditError {
    /// The planner refused the change (bad input).
    Plan(majan_core::CoreError),
    /// The database refused the DDL or was unreachable.
    Apply(majan_core::ports::PortError),
}

impl From<majan_core::ports::PortError> for EditError {
    fn from(e: majan_core::ports::PortError) -> Self {
        EditError::Apply(e)
    }
}

impl From<sqlx::Error> for EditError {
    fn from(e: sqlx::Error) -> Self {
        EditError::Apply(e.into())
    }
}

impl Engine {
    /// Plans a data-model change against the catalog and applies it in one
    /// transaction, holding the schema lock throughout. Two edits planned from
    /// the same catalog would otherwise overwrite each other's definition
    /// (a lost update), so the catalog is read only once the lock is held.
    pub async fn edit(
        &self,
        plan: impl FnOnce(&majan_core::ddl::Catalog) -> majan_core::CoreResult<SchemaPlan>,
    ) -> Result<SchemaPlan, EditError> {
        self.edit_with(&[], plan).await
    }

    /// [`Engine::edit`] for a plan that may use panel extensions of
    /// `plugins` about to be installed with it (a template's).
    pub async fn edit_with(
        &self,
        plugins: &[majan_core::plugin::Plugin],
        plan: impl FnOnce(&majan_core::ddl::Catalog) -> majan_core::CoreResult<SchemaPlan>,
    ) -> Result<SchemaPlan, EditError> {
        let mut tx = self.pool.begin().await?;
        lock_schema(&mut tx).await?;
        let rows: Vec<sqlx::types::Json<Collection>> =
            sqlx::query_scalar("SELECT definition FROM majan_collections ORDER BY name").fetch_all(&mut *tx).await?;
        let catalog = rows
            .into_iter()
            .map(|j| (j.0.name.to_string(), j.0))
            .chain(std::iter::once((majan_core::schema::FILES.to_owned(), majan_core::schema::files_collection())))
            .collect();
        let plan = plan(&catalog).map_err(EditError::Plan)?;
        majan_core::ddl::guard(&self.dialect, &catalog, &plan).map_err(EditError::Plan)?;
        // New `ext:` interfaces and extension layouts must name an entry of
        // an installed, enabled plugin that fits.
        super::panel_extensions::check_plan(&mut tx, &catalog, &plan, plugins).await?;
        apply_in(&mut tx, &plan).await?;
        tx.commit().await?;
        Ok(plan)
    }
}

/// Runs a plan's DDL and catalog writes inside `tx`. PostgreSQL DDL is
/// transactional: either the whole edit lands or nothing does (in
/// schema-per-tenant installs, in every tenant's schema at once).
async fn apply_in(tx: &mut sqlx::Transaction<'static, Pg>, plan: &SchemaPlan) -> PortResult<()> {
    {
        // Every plan passes the adopted-table guard, whichever path built it.
        let rows: Vec<sqlx::types::Json<Collection>> = sqlx::query_scalar("SELECT definition FROM majan_collections")
            .fetch_all(&mut **tx)
            .await?;
        let catalog: majan_core::ddl::Catalog = rows.into_iter().map(|j| (j.0.name.to_string(), j.0)).collect();
        majan_core::ddl::guard(&Postgres, &catalog, plan)?;
        if super::tenancy::per_schema() {
            let tenants: Vec<i64> = sqlx::query_scalar("SELECT id FROM majan_tenants ORDER BY id").fetch_all(&mut **tx).await?;
            for tenant in tenants {
                let path = format!("\"{}\", public", majan_core::tenancy::schema_name(tenant));
                sqlx::query("SELECT set_config('search_path', $1, true)").bind(&path).execute(&mut **tx).await?;
                for statement in &plan.ddl {
                    sqlx::query(AssertSqlSafe(statement.clone())).execute(&mut **tx).await?;
                }
            }
            sqlx::query("SELECT set_config('search_path', 'public', true)").execute(&mut **tx).await?;
        } else {
            for statement in &plan.ddl {
                sqlx::query(AssertSqlSafe(statement.clone())).execute(&mut **tx).await?;
            }
        }
        for c in &plan.upsert {
            sqlx::query(
                "INSERT INTO majan_collections (name, definition, created_at, updated_at) VALUES ($1, $2, now(), now())
                 ON CONFLICT (name) DO UPDATE SET definition = EXCLUDED.definition, updated_at = now()",
            )
            .bind(c.name.as_str())
            .bind(sqlx::types::Json(c))
            .execute(&mut **tx)
            .await?;
        }
        // Stored rows follow column renames: revisions keep working, and a
        // revert writes the field under its new name.
        for (collection, from, to) in &plan.renamed_fields {
            for column in ["data", "delta"] {
                let sql = format!(
                    "UPDATE majan_revisions SET {column} = ({column} - $2) || jsonb_build_object($3::text, {column} -> $2)
                     WHERE collection = $1 AND {column} ? $2"
                );
                sqlx::query(AssertSqlSafe(sql)).bind(collection).bind(from).bind(to).execute(&mut **tx).await?;
            }
            sqlx::query(
                "UPDATE majan_versions SET delta = (delta - $2) || jsonb_build_object($3::text, delta -> $2)
                 WHERE collection = $1 AND delta ? $2",
            )
            .bind(collection)
            .bind(from)
            .bind(to)
            .execute(&mut **tx)
            .await?;
            sqlx::query(
                "UPDATE majan_shares SET fields = array_replace(fields, $2, $3)
                 WHERE collection = $1 AND $2 = ANY(fields)",
            )
            .bind(collection)
            .bind(from)
            .bind(to)
            .execute(&mut **tx)
            .await?;
        }
        for name in &plan.delete {
            sqlx::query("DELETE FROM majan_collections WHERE name = $1").bind(name).execute(&mut **tx).await?;
            // A dropped collection's history goes with it: a new collection of
            // the same name must not inherit it.
            for table in ["majan_revisions", "majan_versions", "majan_comments", "majan_shares"] {
                let sql = format!("DELETE FROM {table} WHERE collection = $1");
                sqlx::query(AssertSqlSafe(sql)).bind(name).execute(&mut **tx).await?;
            }
        }
        // Share links drop fields that are gone, so a field added later under
        // the same name is never shown; a link left with none is revoked.
        for c in &plan.upsert {
            let names: Vec<&str> = c.fields.iter().map(|f| f.name.as_str()).collect();
            sqlx::query(
                "UPDATE majan_shares
                    SET fields = ARRAY(SELECT f FROM unnest(fields) f WHERE f = ANY($2)),
                        revoked_at = CASE WHEN fields && $2 THEN revoked_at ELSE coalesce(revoked_at, now()) END
                  WHERE collection = $1 AND fields IS NOT NULL AND NOT (fields <@ $2)",
            )
            .bind(c.name.as_str())
            .bind(&names)
            .execute(&mut **tx)
            .await?;
        }
        // Saved views keep their field names right, in the same transaction.
        super::bookmarks::follow_schema(tx, &plan.renamed_fields, &plan.upsert, &plan.delete).await?;
        // So do app panels (resources, widgets, navigation).
        super::panels::follow_schema(tx, &plan.renamed_fields, &plan.upsert, &plan.delete).await?;
        Ok(())
    }
}

/// One statement of a batch write.
pub enum BatchStep<'a> {
    /// Returns rows as a JSON array (insert, update); an empty array means
    /// no row matched.
    Rows(&'a Compiled),
    /// Returns the number of rows changed (delete); zero means none matched.
    Count(&'a Compiled),
}

impl Engine {
    /// Runs every step in one transaction (in the tenant's scope, like a
    /// single write). If a step matches no row, nothing is committed and
    /// `Ok(Err(i))` names the step.
    pub async fn write_batch(&self, steps: &[BatchStep<'_>]) -> PortResult<Result<Vec<Value>, usize>> {
        let mut tx = match tenant_tx(&self.pool).await? {
            Some(tx) => tx,
            None => self.pool.begin().await?,
        };
        let mut out = Vec::with_capacity(steps.len());
        for (i, step) in steps.iter().enumerate() {
            match step {
                BatchStep::Rows(c) => {
                    let q = bind_all(sqlx::query(AssertSqlSafe(c.sql.clone())), &c.binds);
                    let row = q.fetch_one(&mut *tx).await?;
                    let rows = sqlx::Row::try_get::<sqlx::types::Json<Value>, _>(&row, 0)?.0;
                    if rows.as_array().is_none_or(Vec::is_empty) {
                        return Ok(Err(i));
                    }
                    out.push(rows);
                }
                BatchStep::Count(c) => {
                    let q = bind_all(sqlx::query(AssertSqlSafe(c.sql.clone())), &c.binds);
                    let n = q.execute(&mut *tx).await?.rows_affected();
                    if n == 0 {
                        return Ok(Err(i));
                    }
                    out.push(Value::from(n));
                }
            }
        }
        tx.commit().await?;
        Ok(Ok(out))
    }
}

impl Engine {
    /// An engine whose pool never connects until used: for tests that build
    /// queries or schemas without a database.
    #[cfg(test)]
    pub fn unconnected() -> Self {
        let pool = PgPoolOptions::new().connect_lazy("postgres://127.0.0.1:1/none").expect("lazy pool");
        Engine { pool, dialect: Postgres }
    }

    /// Creates a tenant's schema in `schema_per_tenant` installs and builds
    /// every collection in it, inside the caller's transaction.
    pub async fn create_tenant_schema(&self, tx: &mut sqlx::Transaction<'static, Pg>, tenant: i64) -> PortResult<()> {
        let collections = self.list().await?;
        let catalog = collections.into_iter().map(|c| (c.name.to_string(), c)).collect();
        let ddl = majan_core::ddl::Planner::new(&self.dialect, &catalog, true).build_all()?;
        // The name comes from the numeric id (see `schema_name`), never from input.
        let schema = format!("\"{}\"", majan_core::tenancy::schema_name(tenant));
        sqlx::query(AssertSqlSafe(format!("CREATE SCHEMA {schema}"))).execute(&mut **tx).await?;
        sqlx::query("SELECT set_config('search_path', $1, true)").bind(format!("{schema}, public")).execute(&mut **tx).await?;
        for statement in ddl {
            sqlx::query(AssertSqlSafe(statement)).execute(&mut **tx).await?;
        }
        sqlx::query("SELECT set_config('search_path', 'public', true)").execute(&mut **tx).await?;
        // The plain role that data queries run as (RLS) needs the same rights
        // it has in `public`, now and for tables added by later edits.
        let role = std::env::var("MAJAN_RLS_ROLE").unwrap_or_else(|_| "majan_app".into());
        if !role.is_empty() && majan_core::ident::Ident::parse(&role).is_ok() {
            for grant in [
                format!("GRANT USAGE ON SCHEMA {schema} TO \"{role}\""),
                format!("GRANT SELECT, INSERT, UPDATE, DELETE ON ALL TABLES IN SCHEMA {schema} TO \"{role}\""),
                format!("GRANT USAGE, SELECT ON ALL SEQUENCES IN SCHEMA {schema} TO \"{role}\""),
                format!("ALTER DEFAULT PRIVILEGES IN SCHEMA {schema} GRANT SELECT, INSERT, UPDATE, DELETE ON TABLES TO \"{role}\""),
                format!("ALTER DEFAULT PRIVILEGES IN SCHEMA {schema} GRANT USAGE, SELECT ON SEQUENCES TO \"{role}\""),
            ] {
                sqlx::query(AssertSqlSafe(grant)).execute(&mut **tx).await?;
            }
        }
        Ok(())
    }

    /// An engine on another pool: a branch database (`services/branches.rs`).
    pub(crate) fn with_pool(pool: PgPool) -> Self {
        Engine { pool, dialect: Postgres }
    }

    pub fn pool(&self) -> &PgPool {
        &self.pool
    }

    pub async fn dashboard(&self, key: &str) -> PortResult<Value> {
        let row: Option<sqlx::types::Json<Value>> =
            sqlx::query_scalar("SELECT definition FROM majan_dashboards WHERE key = $1").bind(key).fetch_optional(&self.pool).await?;
        Ok(row.map(|j| j.0).unwrap_or_else(|| serde_json::json!({ "widgets": [] })))
    }

    pub async fn save_dashboard(&self, key: &str, def: &Value) -> PortResult<()> {
        sqlx::query(
            "INSERT INTO majan_dashboards (key, definition, created_at, updated_at) VALUES ($1, $2, now(), now())
             ON CONFLICT (key) DO UPDATE SET definition = EXCLUDED.definition, version = majan_dashboards.version + 1, updated_at = now()",
        )
        .bind(key)
        .bind(sqlx::types::Json(def))
        .execute(&self.pool)
        .await?;
        Ok(())
    }
}

/// Writes an audit row with `ex`: the pool, or a transaction whose work the
/// row must commit (or roll back) with.
pub async fn record_with<'e>(ex: impl sqlx::PgExecutor<'e>, e: AuditEntry) -> Result<(), sqlx::Error> {
    // The tenant the work ran in (request context or background scope).
    record_in(ex, e, super::tenancy::current_tenant()).await
}

/// Writes an audit row about `tenant`, for work whose subject belongs to a
/// tenant other than the request's scope (accounts, branding).
pub async fn record_in<'e>(ex: impl sqlx::PgExecutor<'e>, e: AuditEntry, tenant: Option<i64>) -> Result<(), sqlx::Error> {
    sqlx::query(
        "INSERT INTO majan_activity (actor, action, collection, item, ip, payload, tenant_id) VALUES ($1, $2, $3, $4, $5, $6, $7)",
    )
    .bind(e.actor)
    .bind(e.action)
    .bind(e.collection)
    .bind(e.item)
    .bind(e.ip)
    .bind(e.payload.map(sqlx::types::Json))
    .bind(tenant)
    .execute(ex)
    .await?;
    Ok(())
}

impl AuditLog for Engine {
    async fn record(&self, e: AuditEntry) -> PortResult<()> {
        record_with(&self.pool, e).await?;
        Ok(())
    }
}
