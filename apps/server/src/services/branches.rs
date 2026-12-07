//! Database branches (`majan_core::branch`): a branch is another database
//! of the same cluster, `<main>__br_<name>`, made with `pg_dump` of Majan's
//! own schemas and `pg_restore`. Running a server process with
//! `DATABASE_URL` on it gives a preview environment; model changes made
//! there are promoted to main through the schema snapshots
//! (`services/schema.rs`).
//!
//! A branch process knows it is one from the `majan_branch` marker row in
//! its database ([`boot`]). It refuses to start with its parent's `APP_KEY`
//! (current or previous) or Redis database, and mutes outgoing effects
//! ([`mute`]): mail, SMS, WhatsApp, flow HTTP requests, backups, restores and
//! deletes of stored objects.

use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::time::Duration;

use majan_core::branch::{self, Data, Name, SchemaKind};
use majan_core::ports::{AuditEntry, AuditLog, SchemaRepository};
use majan_core::snapshot::Diff;
use serde::Serialize;
use serde_json::{Value, json};
use sha2::Digest;
use sqlx::postgres::{PgPool, PgPoolOptions};
use sqlx::{AssertSqlSafe, Row};

use super::engine::Engine;
use super::schema::{self, ApplyError};
use crate::http::error;

/// Serializes branch creation and removal across server processes.
const BRANCH_LOCK: i64 = 0x6d61_6a61_6e5f_6272;

static CURRENT: OnceLock<Option<String>> = OnceLock::new();

/// The branch this process runs, or `None` on a main database (and before
/// [`boot`] ran, as in unit tests).
pub fn current() -> Option<&'static str> {
    CURRENT.get().and_then(|c| c.as_deref())
}

/// In a branch, the stand-in result of an outgoing effect that was not
/// performed. The log names the effect only, never its content.
pub fn mute(effect: &'static str) -> Option<Value> {
    let name = current()?;
    tracing::info!(branch = %name, effect, "outgoing effect skipped in a branch");
    Some(json!({ "skipped": "branch" }))
}

fn fail(msg: impl Into<String>) -> laravel::Error {
    laravel::Error::msg(msg.into())
}

fn db(e: sqlx::Error) -> laravel::Error {
    fail(format!("database: {e}"))
}

/// Runs once at startup (serve, schedule, workers and console commands that
/// use the database): reads the marker and refuses to start a branch that
/// shares its parent's key or Redis database, or a branch database whose
/// marker is gone. Commands that never touch the database skip it.
pub async fn boot() -> laravel::Result<()> {
    let command = std::env::args().nth(1);
    if std::env::var("DATABASE_URL").is_err() || branch::command_skips_check(command.as_deref()) {
        let _ = CURRENT.set(None);
        return Ok(());
    }
    let pool = super::engine::shared()?.pool();
    let refuse = |why: String| fail(format!("Majan will not start: {why}"));
    let row = sqlx::query("SELECT current_database()::text, to_regclass('majan_branch') IS NOT NULL")
        .fetch_one(pool)
        .await
        .map_err(|e| refuse(format!("cannot tell whether this database is a branch ({e})")))?;
    let (database, marked): (String, bool) = (row.get(0), row.get(1));
    if !marked {
        if branch::looks_like_branch(&database) {
            return Err(refuse(format!(
                "`{database}` is named like a branch database but has no branch marker"
            )));
        }
        let _ = CURRENT.set(None);
        return Ok(());
    }
    let marker: Option<(String, String, String)> =
        sqlx::query_as("SELECT name, key_check, redis_check FROM majan_branch LIMIT 1")
            .fetch_optional(pool)
            .await
            .map_err(|e| refuse(format!("the branch marker cannot be read ({e})")))?;
    let Some((name, key_check, redis_check)) = marker else {
        return Err(refuse("the branch marker of this database is empty".into()));
    };
    let key = std::env::var("APP_KEY").unwrap_or_default();
    let previous = std::env::var("APP_PREVIOUS_KEYS").unwrap_or_default();
    let redis = std::env::var("REDIS_URL").unwrap_or_default();
    if let Some(why) = branch::refuse_start(&key, &previous, &redis, &key_check, &redis_check) {
        return Err(refuse(format!("branch `{name}`: {why}")));
    }
    tracing::info!(branch = %name, "running a database branch: mail, messages, requests and backups are muted");
    let _ = CURRENT.set(Some(name));
    Ok(())
}

/// A branch as listed.
#[derive(Debug, Clone, Serialize)]
pub struct Branch {
    pub name: String,
    pub database: String,
    pub data: Data,
    pub created_at: String,
    pub created_by: Option<i64>,
    pub exists: bool,
}

/// Who asks for a create or delete, for the registry and the audit log.
pub struct Actor {
    /// The panel admin, or `None` for the console.
    pub admin: Option<i64>,
    pub ip: Option<String>,
}

impl Actor {
    pub fn console() -> Self {
        Self { admin: None, ip: None }
    }

    /// Records a branch action. Called inside the task that did the work, so
    /// a request that times out or disconnects still leaves its entry.
    async fn audit(&self, engine: &Engine, payload: Value) {
        let entry = AuditEntry {
            actor: self
                .admin
                .map_or_else(|| "console".to_owned(), |id| format!("admin:{id}")),
            action: "branch".into(),
            collection: "majan_branches".into(),
            item: None,
            ip: self.ip.clone(),
            payload: Some(payload),
        };
        if let Err(e) = engine.record(entry).await {
            tracing::error!(error = %e, "audit log write failed");
        }
    }
}

const SELECT: &str = "SELECT b.name, b.database, b.data, b.created_by,
        to_char(b.created_at AT TIME ZONE 'UTC', 'YYYY-MM-DD\"T\"HH24:MI:SS\"Z\"') AS created_at,
        EXISTS (SELECT 1 FROM pg_database d WHERE d.datname = b.database) AS present
    FROM majan_branches b";

fn from_row(r: &sqlx::postgres::PgRow) -> Branch {
    Branch {
        name: r.get("name"),
        database: r.get("database"),
        data: Data::parse(Some(r.get::<String, _>("data").as_str())).unwrap_or_default(),
        created_at: r.get("created_at"),
        created_by: r.get("created_by"),
        exists: r.get("present"),
    }
}

pub async fn list(engine: &Engine) -> laravel::Result<Vec<Branch>> {
    let rows = sqlx::query(AssertSqlSafe(format!("{SELECT} ORDER BY b.name")))
        .fetch_all(engine.pool())
        .await
        .map_err(db)?;
    Ok(rows.iter().map(from_row).collect())
}

/// A branch name from a request: 422 when it is not one.
pub fn name(raw: &str) -> laravel::Result<Name> {
    Name::parse(raw).map_err(error::core)
}

/// A registered branch, or 404.
pub async fn find(engine: &Engine, name: &Name) -> laravel::Result<Branch> {
    let row = sqlx::query(AssertSqlSafe(format!("{SELECT} WHERE b.name = $1")))
        .bind(name.as_str())
        .fetch_optional(engine.pool())
        .await
        .map_err(db)?;
    row.as_ref()
        .map(from_row)
        .ok_or_else(|| laravel::abort_with(404, "no such branch"))
}

async fn current_database(pool: &PgPool) -> laravel::Result<String> {
    sqlx::query_scalar("SELECT current_database()::text")
        .fetch_one(pool)
        .await
        .map_err(db)
}

/// Holds the branch lock (session level) on one connection taken out of
/// the pool. Released explicitly; when dropped without a release (an error
/// path or a panic), the connection is closed instead of going back to the
/// pool, and closing the session ends the lock.
struct Lock(Option<sqlx::pool::PoolConnection<sqlx::Postgres>>);

impl Lock {
    async fn take(pool: &PgPool) -> laravel::Result<Self> {
        let mut conn = pool.acquire().await.map_err(db)?;
        let got: bool = sqlx::query_scalar("SELECT pg_try_advisory_lock($1)")
            .bind(BRANCH_LOCK)
            .fetch_one(&mut *conn)
            .await
            .map_err(db)?;
        if !got {
            return Err(laravel::abort_with(
                409,
                "another branch is being made or removed; try again",
            ));
        }
        Ok(Self(Some(conn)))
    }

    async fn release(mut self) {
        let Some(mut conn) = self.0.take() else {
            return;
        };
        let unlocked = sqlx::query("SELECT pg_advisory_unlock($1)")
            .bind(BRANCH_LOCK)
            .execute(&mut *conn)
            .await;
        if unlocked.is_err() {
            drop(conn.detach());
        }
    }
}

impl Drop for Lock {
    fn drop(&mut self) {
        if let Some(conn) = self.0.take() {
            // Never back into the pool while it may still hold the lock.
            drop(conn.detach());
        }
    }
}

/// Makes a branch: platform only (checked by the caller). Runs in its own
/// task, so a request that times out or disconnects still finishes, cleans
/// up and writes its audit entry.
pub async fn create(engine: &Engine, raw_name: &str, data: Data, actor: Actor) -> laravel::Result<Branch> {
    if let Some(here) = current() {
        return Err(laravel::abort_with(
            403,
            format!("this server runs branch `{here}`; make branches from the main database"),
        ));
    }
    let name = name(raw_name)?;
    let engine = engine.clone();
    tokio::spawn(async move {
        let lock = Lock::take(engine.pool()).await?;
        let out = create_locked(&engine, &name, data, actor.admin).await;
        lock.release().await;
        let b = out?;
        actor
            .audit(
                &engine,
                json!({ "op": "create", "name": b.name, "data": b.data, "database": b.database }),
            )
            .await;
        Ok(b)
    })
    .await
    .map_err(|e| fail(format!("branch task: {e}")))?
}

/// The marker of a branch database: (name, parent), or `None` when the
/// database has none or cannot be opened.
async fn marker_of(database: &str) -> Option<(String, String)> {
    let pool = connect(database).await.ok()?;
    let marker = sqlx::query_as("SELECT name, parent FROM majan_branch LIMIT 1")
        .fetch_optional(&pool)
        .await
        .ok()
        .flatten();
    pool.close().await;
    marker
}

async fn create_locked(engine: &Engine, name: &Name, data: Data, admin: Option<i64>) -> laravel::Result<Branch> {
    let pool = engine.pool();
    let main = current_database(pool).await?;
    let database = branch::database_name(&main, name).map_err(error::core)?;
    if engine.list().await.map_err(error::port)?.iter().any(|c| c.is_adopted()) {
        return Err(laravel::abort_with(
            409,
            "branches are not available while the model has adopted tables (they live outside Majan's schemas)",
        ));
    }
    let (registered, present): (bool, bool) = sqlx::query_as(
        "SELECT EXISTS (SELECT 1 FROM majan_branches WHERE name = $1 OR database = $2),
                EXISTS (SELECT 1 FROM pg_database WHERE datname = $2)",
    )
    .bind(name.as_str())
    .bind(&database)
    .fetch_one(pool)
    .await
    .map_err(db)?;
    if registered {
        return Err(laravel::abort_with(
            409,
            format!("branch `{}` already exists", name.as_str()),
        ));
    }
    if present {
        // Left over by a create that never registered it: drop it only when
        // it carries this branch's marker for this database.
        match marker_of(&database).await {
            Some((n, p)) if n == name.as_str() && p == main => {
                tracing::warn!(database = %database, "dropping an unregistered branch database left by a failed create");
                drop_database(pool, &database).await?;
            }
            _ => {
                return Err(laravel::abort_with(
                    409,
                    format!("a database named `{database}` exists and is not a branch of this one; it was left alone"),
                ));
            }
        }
    }
    let plan = plan(pool, data).await?;
    remove_stale_dumps().await;
    sqlx::query(AssertSqlSafe(format!("CREATE DATABASE {}", branch::quote(&database))))
        .execute(pool)
        .await
        .map_err(|e| fail(format!("cannot create the branch database: {e}")))?;
    // From here on, a failure drops the database this call made.
    match fill(engine, &main, &database, name, data, &plan, admin).await {
        Ok(b) => {
            tracing::info!(branch = %name.as_str(), data = data.as_str(), "database branch created");
            Ok(b)
        }
        Err(e) => {
            if let Err(drop) = drop_database(pool, &database).await {
                tracing::error!(database = %database, error = %drop, "a failed branch database could not be dropped");
            }
            Err(e)
        }
    }
}

/// What goes into a branch: the schemas, and the tables dumped without rows.
struct Plan {
    schemas: Vec<String>,
    /// (schema, table) dumped without rows.
    empty: Vec<(String, String)>,
}

/// Majan's tables (schema, table, kind) on `pool`, refusing names that
/// cannot be passed to `pg_dump` exactly.
async fn tables(pool: &PgPool, schemas: &[String]) -> laravel::Result<Vec<(String, String, SchemaKind)>> {
    let main: String = sqlx::query_scalar("SELECT current_schema()::text")
        .fetch_one(pool)
        .await
        .map_err(db)?;
    let rows: Vec<(String, String)> = sqlx::query_as(
        "SELECT n.nspname::text, c.relname::text FROM pg_class c
           JOIN pg_namespace n ON n.oid = c.relnamespace
          WHERE c.relkind IN ('r', 'p') AND n.nspname = ANY($1) ORDER BY 1, 2",
    )
    .bind(schemas)
    .fetch_all(pool)
    .await
    .map_err(db)?;
    let mut out = Vec::with_capacity(rows.len());
    for (s, t) in rows {
        if majan_core::ident::Ident::parse(&t).is_err() {
            return Err(laravel::abort_with(
                409,
                format!("the table `{s}.{t}` has a name branches cannot copy safely"),
            ));
        }
        let kind = if s == main {
            SchemaKind::Main
        } else {
            SchemaKind::Tenant
        };
        out.push((s, t, kind));
    }
    Ok(out)
}

/// Lists Majan's tables, decides which keep their rows, and refuses foreign
/// keys from a kept table to an emptied one or out of Majan's schemas.
async fn plan(pool: &PgPool, data: Data) -> laravel::Result<Plan> {
    let schemas = super::backup::own_schemas(pool).await?;
    let all = tables(pool, &schemas).await?;
    let kind_of = |s: &str| {
        all.iter()
            .find(|(sc, _, _)| sc == s)
            .map_or(SchemaKind::Tenant, |(_, _, k)| *k)
    };
    let empty = all
        .iter()
        .filter(|(_, t, k)| !branch::keeps(*k, t, data))
        .map(|(s, t, _)| (s.clone(), t.clone()))
        .collect();
    let fks: Vec<(String, String, String, String)> = sqlx::query_as(
        "SELECT cn.nspname::text, c.relname::text, fn.nspname::text, f.relname::text
           FROM pg_constraint k
           JOIN pg_class c ON c.oid = k.conrelid JOIN pg_namespace cn ON cn.oid = c.relnamespace
           JOIN pg_class f ON f.oid = k.confrelid JOIN pg_namespace fn ON fn.oid = f.relnamespace
          WHERE k.contype = 'f' AND cn.nspname = ANY($1)",
    )
    .bind(&schemas)
    .fetch_all(pool)
    .await
    .map_err(db)?;
    if let Some((s, t, ts, tt)) = fks.iter().find(|(_, _, ts, _)| !schemas.contains(ts)) {
        return Err(laravel::abort_with(
            409,
            format!("`{s}.{t}` references `{ts}.{tt}`, outside Majan's schemas"),
        ));
    }
    let refs: Vec<branch::Reference> = fks
        .iter()
        .map(|(s, t, ts, tt)| ((kind_of(s), t.as_str()), (kind_of(ts), tt.as_str())))
        .collect();
    let dangling = branch::dangling(&refs, data);
    if !dangling.is_empty() {
        let list: Vec<String> = dangling.iter().map(|(a, b)| format!("{a} -> {b}")).collect();
        return Err(laravel::abort_with(
            409,
            format!(
                "these tables would keep rows that point at emptied tables: {}",
                list.join(", ")
            ),
        ));
    }
    Ok(Plan { schemas, empty })
}

const DUMP_PREFIX: &str = "branch-";
const DUMP_SUFFIX: &str = ".tmp";

fn dump_path(name: &Name) -> PathBuf {
    // Not a backup name: backup listings and pruning never see it.
    super::backup::dir().join(format!("{DUMP_PREFIX}{}{DUMP_SUFFIX}", name.as_str()))
}

/// Removes temporary dumps a crashed create left behind. Runs under the
/// branch lock, so no other create is writing one.
async fn remove_stale_dumps() {
    let Ok(mut entries) = tokio::fs::read_dir(super::backup::dir()).await else {
        return;
    };
    while let Ok(Some(e)) = entries.next_entry().await {
        let n = e.file_name().to_string_lossy().into_owned();
        if n.starts_with(DUMP_PREFIX) && n.ends_with(DUMP_SUFFIX) {
            let _ = tokio::fs::remove_file(e.path()).await;
        }
    }
}

/// Removes the file when dropped, on every path out of [`fill`].
struct TempFile(PathBuf);

impl Drop for TempFile {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

async fn dump_and_restore(database: &str, plan: &Plan, file: &Path) -> laravel::Result<()> {
    let target = file.to_string_lossy().into_owned();
    let mut args: Vec<String> = vec![
        "--format=custom".into(),
        "--no-owner".into(),
        "--compress=1".into(),
        "--file".into(),
        target.clone(),
    ];
    args.extend(super::backup::schema_args(&plan.schemas));
    args.extend(plan.empty.iter().map(|(s, t)| format!("--exclude-table-data={s}.{t}")));
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    super::backup::run_output_on(None, "pg_dump", &args).await?;
    super::backup::run_output_on(
        Some(database),
        "pg_restore",
        &[
            "--clean",
            "--if-exists",
            "--no-owner",
            "--single-transaction",
            "--exit-on-error",
            "--dbname",
            database,
            &target,
        ],
    )
    .await
    .map(|_| ())
}

/// Dumps main into a temporary file, restores it into the new database,
/// checks every table the allowlist empties is empty, replaces secrets,
/// and writes the marker and the registry row.
async fn fill(
    engine: &Engine,
    main: &str,
    database: &str,
    name: &Name,
    data: Data,
    plan: &Plan,
    admin: Option<i64>,
) -> laravel::Result<Branch> {
    let dir = super::backup::dir();
    tokio::fs::create_dir_all(&dir)
        .await
        .map_err(|e| fail(format!("cannot create {}: {e}", dir.display())))?;
    let file = TempFile(dump_path(name));
    dump_and_restore(database, plan, &file.0).await?;
    drop(file);

    let pool = connect(database).await?;
    let prepared = async {
        check_rows(&pool, data).await?;
        scrub(&pool).await?;
        mark(&pool, main, name).await
    }
    .await;
    pool.close().await;
    prepared?;

    let row = sqlx::query(AssertSqlSafe(format!(
        "WITH b AS (INSERT INTO majan_branches (name, database, data, created_by) VALUES ($1, $2, $3, $4) RETURNING *)
         {}",
        SELECT.replace("majan_branches b", "b")
    )))
    .bind(name.as_str())
    .bind(database)
    .bind(data.as_str())
    .bind(admin)
    .fetch_one(engine.pool())
    .await
    .map_err(db)?;
    Ok(from_row(&row))
}

/// Lists the tables again inside the branch and checks that every one the
/// allowlist empties holds no row (a table made during the dump would).
async fn check_rows(pool: &PgPool, data: Data) -> laravel::Result<()> {
    let schemas = super::backup::own_schemas(pool).await?;
    for (s, t, kind) in tables(pool, &schemas).await? {
        if branch::keeps(kind, &t, data) {
            continue;
        }
        // The table name passed `Ident::parse`; the schema is Majan's own.
        let sql = format!("SELECT EXISTS (SELECT 1 FROM \"{s}\".\"{t}\")");
        let rows: bool = sqlx::query_scalar(AssertSqlSafe(sql))
            .fetch_one(pool)
            .await
            .map_err(db)?;
        if rows {
            return Err(fail(format!("`{s}.{t}` was copied with rows; the branch was not made")));
        }
    }
    Ok(())
}

fn random_hex(bytes: usize) -> String {
    let mut b = vec![0u8; bytes];
    rand::RngCore::fill_bytes(&mut rand::rng(), &mut b);
    hex::encode(b)
}

/// Replaces secrets the kept tables carry, so nothing signed for or by main
/// works against the branch: webhook secrets of flows, client secrets of
/// sign-in apps (a hash of a new value nobody knows), remember tokens.
/// Password hashes stay, so admins sign in to the preview as usual.
async fn scrub(pool: &PgPool) -> laravel::Result<()> {
    let mut tx = pool.begin().await.map_err(db)?;
    // By id: keys repeat across tenants.
    let flows: Vec<i64> = sqlx::query_scalar("SELECT id FROM majan_flows WHERE secret IS NOT NULL")
        .fetch_all(&mut *tx)
        .await
        .map_err(db)?;
    for id in flows {
        sqlx::query("UPDATE majan_flows SET secret = $2 WHERE id = $1")
            .bind(id)
            .bind(random_hex(24))
            .execute(&mut *tx)
            .await
            .map_err(db)?;
    }
    let clients: Vec<i64> = sqlx::query_scalar("SELECT id FROM majan_oidc_clients WHERE secret_hash IS NOT NULL")
        .fetch_all(&mut *tx)
        .await
        .map_err(db)?;
    for id in clients {
        let hash = hex::encode(sha2::Sha256::digest(random_hex(32).as_bytes()));
        sqlx::query("UPDATE majan_oidc_clients SET secret_hash = $2 WHERE id = $1")
            .bind(id)
            .bind(hash)
            .execute(&mut *tx)
            .await
            .map_err(db)?;
    }
    for sql in [
        "UPDATE majan_admins SET remember_token = NULL WHERE remember_token IS NOT NULL",
        "UPDATE users SET remember_token = NULL WHERE remember_token IS NOT NULL",
    ] {
        sqlx::query(sql).execute(&mut *tx).await.map_err(db)?;
    }
    tx.commit().await.map_err(db)
}

/// Writes the marker row.
async fn mark(pool: &PgPool, main: &str, name: &Name) -> laravel::Result<()> {
    let key = std::env::var("APP_KEY").unwrap_or_default();
    let redis = std::env::var("REDIS_URL").unwrap_or_default();
    let mut tx = pool.begin().await.map_err(db)?;
    sqlx::query(
        "CREATE TABLE majan_branch (
             id SMALLINT PRIMARY KEY DEFAULT 1 CHECK (id = 1),
             name TEXT NOT NULL,
             parent TEXT NOT NULL,
             key_check TEXT NOT NULL,
             redis_check TEXT NOT NULL,
             created_at TIMESTAMPTZ NOT NULL DEFAULT now()
         )",
    )
    .execute(&mut *tx)
    .await
    .map_err(db)?;
    sqlx::query("INSERT INTO majan_branch (name, parent, key_check, redis_check) VALUES ($1, $2, $3, $4)")
        .bind(name.as_str())
        .bind(main)
        .bind(branch::key_check(&key))
        .bind(branch::redis_check(&redis))
        .execute(&mut *tx)
        .await
        .map_err(db)?;
    tx.commit().await.map_err(db)
}

/// A small pool on a branch database (same server, user and options).
async fn connect(database: &str) -> laravel::Result<PgPool> {
    let main = std::env::var("DATABASE_URL").map_err(|_| fail("DATABASE_URL is not set"))?;
    let url = branch::database_url(&main, database).map_err(error::core)?;
    PgPoolOptions::new()
        .max_connections(2)
        .acquire_timeout(Duration::from_secs(10))
        .connect(&url)
        .await
        .map_err(|e| fail(format!("cannot open branch database `{database}`: {e}")))
}

async fn drop_database(pool: &PgPool, database: &str) -> laravel::Result<()> {
    sqlx::query(AssertSqlSafe(format!(
        "DROP DATABASE IF EXISTS {} WITH (FORCE)",
        branch::quote(database)
    )))
    .execute(pool)
    .await
    .map(|_| ())
    .map_err(db)
}

/// Opens a registered branch, after checking its marker names it and this
/// database as its parent.
async fn open(engine: &Engine, b: &Branch) -> laravel::Result<Engine> {
    if !b.exists {
        return Err(laravel::abort_with(404, "the branch database is gone"));
    }
    let main = current_database(engine.pool()).await?;
    let pool = connect(&b.database).await?;
    let marker: Result<Option<(String, String)>, _> = sqlx::query_as("SELECT name, parent FROM majan_branch LIMIT 1")
        .fetch_optional(&pool)
        .await;
    match marker {
        Ok(Some((n, p))) if n == b.name && p == main => Ok(Engine::with_pool(pool)),
        _ => {
            pool.close().await;
            Err(laravel::abort_with(
                409,
                "the branch database does not carry this branch's marker",
            ))
        }
    }
}

async fn branch_snapshot(engine: &Engine, b: &Branch) -> laravel::Result<majan_core::snapshot::Snapshot> {
    let be = open(engine, b).await?;
    let snap = schema::take(&be).await;
    be.pool().close().await;
    snap
}

/// What promoting the branch would change in main, and the branch
/// snapshot's hash (to pass back to [`promote`]).
pub async fn diff(engine: &Engine, name: &Name, allow_delete: bool) -> laravel::Result<(Diff, String)> {
    let b = find(engine, name).await?;
    let snap = branch_snapshot(engine, &b).await?;
    let d = schema::diff(engine, &snap, allow_delete).await?;
    Ok((d, snap.hash))
}

/// Why a promote did not happen.
pub enum PromoteError {
    /// The branch model changed since the reviewed diff.
    BranchChanged {
        branch_hash: String,
    },
    Apply(ApplyError),
}

impl From<laravel::Error> for PromoteError {
    fn from(e: laravel::Error) -> Self {
        PromoteError::Apply(ApplyError::Failed(e))
    }
}

/// Applies the branch model to main, if neither changed since the diff.
pub async fn promote(
    engine: &Engine,
    name: &Name,
    allow_delete: bool,
    hash: &str,
    branch_hash: &str,
) -> Result<Diff, PromoteError> {
    let b = find(engine, name).await?;
    let snap = branch_snapshot(engine, &b).await?;
    if snap.hash != branch_hash {
        return Err(PromoteError::BranchChanged { branch_hash: snap.hash });
    }
    schema::apply(engine, &snap, allow_delete, Some(hash))
        .await
        .map_err(PromoteError::Apply)
}

/// Removes a registered branch. Its database is dropped only when it is the
/// name this database gives the branch and it carries this branch's marker;
/// a database that is already gone only loses its registry row, and an
/// unmarked one is never dropped (409).
pub async fn delete(engine: &Engine, name: &Name, actor: Actor) -> laravel::Result<Branch> {
    let b = find(engine, name).await?;
    let engine = engine.clone();
    let name = name.clone();
    tokio::spawn(async move {
        let pool = engine.pool();
        let main = current_database(pool).await?;
        let expected = branch::database_name(&main, &name).map_err(error::core)?;
        if b.database != expected || b.database == main {
            return Err(laravel::abort_with(
                409,
                "the registered database is not this branch's; it was not dropped",
            ));
        }
        let lock = Lock::take(pool).await?;
        let out = async {
            let present: bool = sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM pg_database WHERE datname = $1)")
                .bind(&b.database)
                .fetch_one(pool)
                .await
                .map_err(db)?;
            if present {
                match marker_of(&b.database).await {
                    Some((n, p)) if n == name.as_str() && p == main => drop_database(pool, &b.database).await?,
                    _ => {
                        return Err(laravel::abort_with(
                            409,
                            "the branch database does not carry this branch's marker; it was not dropped",
                        ));
                    }
                }
            }
            sqlx::query("DELETE FROM majan_branches WHERE name = $1")
                .bind(name.as_str())
                .execute(pool)
                .await
                .map_err(db)?;
            tracing::info!(branch = %name.as_str(), dropped = present, "database branch deleted");
            Ok(present)
        }
        .await;
        lock.release().await;
        let dropped = out?;
        actor
            .audit(
                &engine,
                json!({ "op": "delete", "name": b.name, "database": b.database, "dropped": dropped }),
            )
            .await;
        Ok(b)
    })
    .await
    .map_err(|e| fail(format!("branch task: {e}")))?
}
