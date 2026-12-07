//! Database backups with `pg_dump` (custom format) and restores with
//! `pg_restore`. The password reaches the child process through `PGPASSWORD`
//! only, never its arguments or the logs.
//!
//! A dump holds the whole database (every tenant). It does not hold files on
//! local disks (the uploads volume) or `APP_KEY`; keep both separately.
//!
//! With an off-site disk (the panel's choice, else `MAJAN_BACKUP_DISK`) each
//! dump and its checksum are also copied to `majan-backups/` on that private
//! disk, and a restore fetches a backup from there when it is not on this
//! machine. A failed copy never fails or removes the local backup.

use std::path::{Path, PathBuf};
use std::process::Stdio;

use futures::StreamExt;
use laravel::storage::Disk;
use majan_core::backup::{REMOTE_DIR, listed_name, remote_key, to_prune, valid_name};
use sha2::{Digest, Sha256};
use tokio::io::AsyncWriteExt;
use tokio::process::Command;

const PREFIX: &str = "majan-";
/// Backups made before the rename to Majan. They sort before the new ones,
/// which matches their age.
const LEGACY_PREFIX: &str = "asas-";
const SUFFIX: &str = ".dump";

/// SQL that recreates the role RLS needs. It is cluster-wide, so a dump
/// does not carry it; restores run this before `pg_restore`.
pub const APP_ROLE_SQL: &str = "DO $$
BEGIN
    IF NOT EXISTS (SELECT 1 FROM pg_roles WHERE rolname = 'majan_app') THEN
        CREATE ROLE majan_app NOLOGIN NOSUPERUSER NOBYPASSRLS;
    END IF;
    EXECUTE format('GRANT majan_app TO %I', current_user);
EXCEPTION WHEN insufficient_privilege THEN
    RAISE NOTICE 'majan_app role not created: %', SQLERRM;
END
$$";

/// Backups from before the rename to Majan grant to `asas_app`; the role must
/// exist for their restore. The `rename_to_majan` migration then moves its
/// grants to `majan_app` and drops it.
const LEGACY_ROLE_SQL: &str = "DO $$
BEGIN
    IF NOT EXISTS (SELECT 1 FROM pg_roles WHERE rolname = 'asas_app') THEN
        CREATE ROLE asas_app NOLOGIN NOSUPERUSER NOBYPASSRLS;
    END IF;
EXCEPTION WHEN insufficient_privilege THEN
    RAISE NOTICE 'asas_app role not created: %', SQLERRM;
END
$$";

fn fail(msg: impl Into<String>) -> laravel::Error {
    laravel::Error::msg(msg.into())
}

pub fn dir() -> PathBuf {
    PathBuf::from(
        std::env::var("MAJAN_BACKUP_DIR")
            .ok()
            .filter(|d| !d.trim().is_empty())
            .unwrap_or_else(|| "/app/storage/backups".into()),
    )
}

/// How many backups to keep (oldest are removed after a new one): the
/// panel's setting, else `MAJAN_BACKUP_KEEP`, else 7.
pub async fn keep() -> usize {
    let keep = match super::engine::shared() {
        Ok(engine) => super::settings::backups(engine).await.map(|b| b.keep),
        Err(e) => Err(e),
    };
    usize::from(keep.unwrap_or_else(|_| super::settings::backup_defaults().keep))
}

/// `PG*` variables for the child, from `DATABASE_URL`.
fn pg_env() -> laravel::Result<Vec<(&'static str, String)>> {
    pg_env_for(None)
}

/// `PG*` variables for the child, from `DATABASE_URL`, with another
/// database of the same cluster when `database` is given (branches).
pub(crate) fn pg_env_for(database: Option<&str>) -> laravel::Result<Vec<(&'static str, String)>> {
    let raw = std::env::var("DATABASE_URL").map_err(|_| fail("DATABASE_URL is not set"))?;
    let url = url::Url::parse(&raw).map_err(|_| fail("DATABASE_URL is not a URL"))?;
    if !matches!(url.scheme(), "postgres" | "postgresql") {
        return Err(fail("DATABASE_URL must be a postgres:// URL"));
    }
    let decode = |s: &str| percent_decode(s);
    let mut env = vec![
        ("PGHOST", url.host_str().unwrap_or("localhost").to_owned()),
        ("PGPORT", url.port().unwrap_or(5432).to_string()),
        ("PGUSER", decode(url.username())),
        (
            "PGDATABASE",
            database.map_or_else(|| decode(url.path().trim_start_matches('/')), str::to_owned),
        ),
    ];
    if let Some(p) = url.password() {
        env.push(("PGPASSWORD", decode(p)));
    }
    for (k, v) in url.query_pairs() {
        if k == "sslmode" {
            env.push(("PGSSLMODE", v.into_owned()));
        }
    }
    Ok(env)
}

fn percent_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && i + 2 < bytes.len()
            && let Ok(b) = u8::from_str_radix(std::str::from_utf8(&bytes[i + 1..i + 3]).unwrap_or("zz"), 16)
        {
            out.push(b);
            i += 3;
            continue;
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

async fn run(program: &str, args: &[&str]) -> laravel::Result<()> {
    run_output(program, args).await.map(|_| ())
}

/// Runs a PostgreSQL client tool and returns its standard output.
async fn run_output(program: &str, args: &[&str]) -> laravel::Result<Vec<u8>> {
    run_output_on(None, program, args).await
}

/// Like [`run_output`], against another database of the cluster when given.
pub(crate) async fn run_output_on(database: Option<&str>, program: &str, args: &[&str]) -> laravel::Result<Vec<u8>> {
    let mut cmd = Command::new(program);
    for var in [
        "PGHOST",
        "PGPORT",
        "PGUSER",
        "PGPASSWORD",
        "PGDATABASE",
        "PGSSLMODE",
        "PGSERVICE",
        "PGPASSFILE",
    ] {
        cmd.env_remove(var);
    }
    cmd.envs(pg_env_for(database)?)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let out = cmd.output().await.map_err(|e| {
        fail(format!(
            "could not run {program}: {e} (is the PostgreSQL client installed?)"
        ))
    })?;
    if !out.status.success() {
        let err: String = String::from_utf8_lossy(&out.stderr).chars().take(2000).collect();
        return Err(fail(format!("{program} failed: {err}")));
    }
    Ok(out.stdout)
}

/// A backup file in the backup directory.
pub struct BackupFile {
    pub name: String,
    pub path: PathBuf,
    pub bytes: u64,
}

/// What happened to a new backup's off-site copy.
#[derive(Debug, Clone, serde::Serialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum Offsite {
    Off,
    Stored { disk: String },
    Failed { disk: String, error: String },
}

/// A backup here, off-site, or both.
#[derive(Debug, Clone, serde::Serialize)]
pub struct Listed {
    pub name: String,
    pub bytes: u64,
    pub local: bool,
    pub offsite: bool,
}

/// The disk that receives copies: the panel's choice, else
/// `MAJAN_BACKUP_DISK`. On an empty database (a restore on a new machine)
/// the settings cannot be read, so the environment decides.
pub async fn offsite_disk() -> Option<String> {
    let chosen = match super::engine::shared() {
        Ok(engine) => super::settings::backups(engine).await.ok(),
        Err(_) => None,
    };
    chosen.unwrap_or_else(super::settings::backup_defaults).disk
}

/// The off-site disk, after checking it may hold backups (private, known).
fn open_disk(name: &str) -> laravel::Result<Disk> {
    majan_core::backup::check_disk(&super::profile::load()?.storage, name).map_err(|e| fail(e.to_string()))?;
    laravel::storage::disk(name)
}

/// Names of the backups on the off-site disk, oldest first.
async fn remote_names(disk: &Disk) -> laravel::Result<Vec<String>> {
    if !disk.directory_exists(REMOTE_DIR).await.unwrap_or(false) {
        return Ok(Vec::new());
    }
    let mut keys = disk.files(REMOTE_DIR);
    let mut out = Vec::new();
    while let Some(key) = keys.next().await {
        if let Some(name) = listed_name(&key?) {
            out.push(name.to_owned());
        }
    }
    out.sort();
    Ok(out)
}

/// The file at `path` as a stream of chunks.
async fn file_stream(
    path: &Path,
) -> laravel::Result<impl futures::Stream<Item = Result<bytes::Bytes, std::io::Error>> + Send + 'static> {
    let source = tokio::fs::File::open(path).await.map_err(|e| fail(e.to_string()))?;
    Ok(futures::stream::unfold(source, |mut f| async move {
        use tokio::io::AsyncReadExt;
        let mut buf = vec![0u8; 1024 * 1024];
        match f.read(&mut buf).await {
            Ok(0) => None,
            Ok(n) => {
                buf.truncate(n);
                Some((Ok(bytes::Bytes::from(buf)), f))
            }
            Err(e) => Some((Err(e), f)),
        }
    }))
}

/// Copies a backup and its checksum to the off-site disk, then removes the
/// copies beyond [`keep()`] there. The checksum goes last, so a dump without
/// one is an unfinished copy (a restore refuses it).
async fn copy_offsite(disk_name: &str, b: &BackupFile, sum_line: &str) -> laravel::Result<()> {
    let disk = open_disk(disk_name)?;
    let key = remote_key(&b.name);
    disk.write_stream(&key, file_stream(&b.path).await?).await?;
    let stored = disk.size(&key).await?;
    if stored != b.bytes {
        let _ = disk.delete(&key).await;
        return Err(fail(format!("the off-site copy has {stored} bytes, not {}", b.bytes)));
    }
    disk.put(&remote_key(&format!("{}.sha256", b.name)), sum_line).await?;
    let names = remote_names(&disk).await?;
    let refs: Vec<&str> = names.iter().map(String::as_str).collect();
    for old in to_prune(&refs, keep().await) {
        let _ = disk.delete(&remote_key(&format!("{old}.sha256"))).await;
        let _ = disk.delete(&remote_key(old)).await;
        tracing::info!(backup = %old, disk = %disk_name, "old off-site backup removed");
    }
    Ok(())
}

/// The backups here and off-site, oldest first, and the off-site disk. An
/// off-site disk that cannot be listed is reported, the local list still given.
pub async fn catalog() -> laravel::Result<(Vec<Listed>, Option<String>, Option<String>)> {
    let mut out: Vec<Listed> = list()
        .await?
        .into_iter()
        .map(|b| Listed {
            name: b.name,
            bytes: b.bytes,
            local: true,
            offsite: false,
        })
        .collect();
    let disk = offsite_disk().await;
    let mut error = None;
    if let Some(d) = &disk {
        let remote = match open_disk(d) {
            Ok(disk) => remote_names(&disk).await.map(|n| (disk, n)),
            Err(e) => Err(e),
        };
        match remote {
            Ok((disk, names)) => {
                for name in names {
                    if let Some(l) = out.iter_mut().find(|l| l.name == name) {
                        l.offsite = true;
                    } else {
                        let bytes = disk.size(&remote_key(&name)).await.unwrap_or(0);
                        out.push(Listed {
                            name,
                            bytes,
                            local: false,
                            offsite: true,
                        });
                    }
                }
            }
            Err(e) => {
                tracing::warn!(disk = %d, error = %e, "off-site backups cannot be listed");
                error = Some(e.to_string());
            }
        }
    }
    out.sort_by(|a, b| a.name.cmp(&b.name));
    Ok((out, disk, error))
}

/// Downloads an off-site backup and its checksum into the backup directory.
async fn fetch(name: &str, disk_name: &str) -> laravel::Result<PathBuf> {
    let disk = open_disk(disk_name)?;
    let sum = disk
        .get_with_limit(&remote_key(&format!("{name}.sha256")), 1024)
        .await
        .map_err(|e| fail(format!("no finished off-site backup `{name}` on `{disk_name}`: {e}")))?;
    let dir = dir();
    tokio::fs::create_dir_all(&dir)
        .await
        .map_err(|e| fail(format!("cannot create {}: {e}", dir.display())))?;
    let partial = dir.join(format!(".{name}.partial"));
    let result = async {
        let mut source = disk.read_stream(&remote_key(name)).await?;
        let mut out = tokio::fs::File::create(&partial)
            .await
            .map_err(|e| fail(e.to_string()))?;
        while let Some(chunk) = source.stream.next().await {
            out.write_all(&chunk?).await.map_err(|e| fail(e.to_string()))?;
        }
        out.sync_all().await.map_err(|e| fail(e.to_string()))
    }
    .await;
    if let Err(e) = result {
        let _ = tokio::fs::remove_file(&partial).await;
        return Err(e);
    }
    let path = dir.join(name);
    tokio::fs::write(dir.join(format!("{name}.sha256")), &sum)
        .await
        .map_err(|e| fail(e.to_string()))?;
    tokio::fs::rename(&partial, &path)
        .await
        .map_err(|e| fail(e.to_string()))?;
    tracing::info!(backup = %name, disk = %disk_name, "off-site backup fetched");
    Ok(path)
}

pub async fn list() -> laravel::Result<Vec<BackupFile>> {
    let mut out = Vec::new();
    let Ok(mut entries) = tokio::fs::read_dir(dir()).await else {
        return Ok(out);
    };
    while let Ok(Some(e)) = entries.next_entry().await {
        let name = e.file_name().to_string_lossy().into_owned();
        if (name.starts_with(PREFIX) || name.starts_with(LEGACY_PREFIX)) && name.ends_with(SUFFIX) {
            let bytes = e.metadata().await.map(|m| m.len()).unwrap_or(0);
            out.push(BackupFile {
                name,
                path: e.path(),
                bytes,
            });
        }
    }
    // Names carry a UTC timestamp, so they sort by age.
    out.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(out)
}

async fn sha256_of(path: &Path) -> laravel::Result<String> {
    let bytes = tokio::fs::read(path).await.map_err(|e| fail(e.to_string()))?;
    Ok(hex::encode(Sha256::digest(&bytes)))
}

/// The schemas Majan owns: the one it is installed in and the tenant
/// schemas. Backups and restores cover these only, so the tables of an app
/// Majan shares a database with (adopted tables) are never rolled back.
pub(crate) async fn own_schemas(pool: &sqlx::PgPool) -> laravel::Result<Vec<String>> {
    let names: Vec<String> = sqlx::query_scalar(
        r"SELECT nspname::text FROM pg_namespace
          WHERE nspname = current_schema() OR nspname LIKE 'majan\_tenant\_%' ORDER BY 1",
    )
    .fetch_all(pool)
    .await
    .map_err(|e| fail(e.to_string()))?;
    // Identifiers only: they become pg_dump/pg_restore patterns.
    let names: Vec<String> = names
        .into_iter()
        .filter(|n| majan_core::ident::Ident::parse(n).is_ok())
        .collect();
    if names.is_empty() {
        return Err(fail("cannot tell which schema Majan is installed in"));
    }
    Ok(names)
}

pub(crate) fn schema_args(schemas: &[String]) -> Vec<String> {
    schemas.iter().map(|s| format!("--schema={s}")).collect()
}

/// Dumps the database to `<dir>/majan-<UTC timestamp>.dump` (with a
/// `.sha256` beside it), copies both off-site when a disk is set, then keeps
/// only the newest [`keep()`] backups in each place.
pub async fn create() -> laravel::Result<(BackupFile, Offsite)> {
    if let Some(name) = super::branches::current() {
        return Err(laravel::abort_with(
            403,
            format!("this server runs branch `{name}`; back up its parent instead"),
        ));
    }
    let dir = dir();
    tokio::fs::create_dir_all(&dir)
        .await
        .map_err(|e| fail(format!("cannot create {}: {e}", dir.display())))?;
    let stamp = sqlx::types::chrono::Utc::now().format("%Y%m%d-%H%M%S");
    let name = format!("{PREFIX}{stamp}{SUFFIX}");
    let path = dir.join(&name);
    let partial = dir.join(format!(".{name}.partial"));
    let target = partial.to_string_lossy().into_owned();
    let schemas = schema_args(&own_schemas(super::engine::shared()?.pool()).await?);
    let mut args = vec!["--format=custom", "--no-owner", "--compress=6", "--file", &target];
    args.extend(schemas.iter().map(String::as_str));
    let result = run("pg_dump", &args).await;
    if let Err(e) = result {
        let _ = tokio::fs::remove_file(&partial).await;
        return Err(e);
    }
    tokio::fs::rename(&partial, &path)
        .await
        .map_err(|e| fail(e.to_string()))?;
    let sum = sha256_of(&path).await?;
    let app_key = std::env::var("APP_KEY").unwrap_or_default();
    let sum_line = format!(
        "{sum}  {name}\n{}{}\n",
        majan_core::backup::TAG_PREFIX,
        majan_core::backup::tag(&app_key, &name, &sum)
    );
    tokio::fs::write(dir.join(format!("{name}.sha256")), &sum_line)
        .await
        .map_err(|e| fail(e.to_string()))?;
    let bytes = tokio::fs::metadata(&path).await.map(|m| m.len()).unwrap_or(0);
    tracing::info!(backup = %name, bytes, "database backup written");
    let b = BackupFile { name, path, bytes };
    let offsite = match offsite_disk().await {
        None => Offsite::Off,
        Some(disk) => match copy_offsite(&disk, &b, &sum_line).await {
            Ok(()) => {
                tracing::info!(backup = %b.name, disk = %disk, "backup copied off-site");
                Offsite::Stored { disk }
            }
            Err(e) => {
                tracing::error!(backup = %b.name, disk = %disk, error = %e, "off-site backup copy failed");
                Offsite::Failed {
                    disk,
                    error: e.to_string(),
                }
            }
        },
    };
    prune().await?;
    Ok((b, offsite))
}

async fn prune() -> laravel::Result<()> {
    let all = list().await?;
    let extra = all.len().saturating_sub(keep().await);
    for old in all.into_iter().take(extra) {
        let _ = tokio::fs::remove_file(&old.path).await;
        let _ = tokio::fs::remove_file(old.path.with_file_name(format!("{}.sha256", old.name))).await;
        tracing::info!(backup = %old.name, "old backup removed");
    }
    Ok(())
}

/// A backup by name (in the backup directory, else fetched from the
/// off-site disk: `disk`, else the configured one) or by path.
///
/// The `.sha256` beside it must match, and a fetched copy must carry a tag
/// made with `APP_KEY` (or a previous key): someone who can write to the
/// backup disk cannot plant a dump. `unchecked` skips both (an operator's
/// own dump without a checksum, or one made before tags).
pub async fn resolve(name_or_path: &str, disk: Option<&str>, unchecked: bool) -> laravel::Result<PathBuf> {
    let p = Path::new(name_or_path);
    let mut fetched = false;
    let mut path = if p.components().count() == 1 {
        dir().join(p)
    } else {
        p.to_path_buf()
    };
    if !tokio::fs::try_exists(&path).await.unwrap_or(false) {
        let offsite = match disk {
            Some(d) => Some(d.to_owned()),
            None => offsite_disk().await,
        };
        match offsite {
            Some(d) if valid_name(name_or_path) => {
                path = fetch(name_or_path, &d).await?;
                fetched = true;
            }
            _ => return Err(fail(format!("no backup at {}", path.display()))),
        }
    }
    // A checksum beside the file must match.
    let sum_file = path.with_file_name(format!(
        "{}.sha256",
        path.file_name().unwrap_or_default().to_string_lossy()
    ));
    if unchecked {
        return Ok(path);
    }
    if let Err(why) = check_sum(&path, &sum_file, fetched).await {
        // A fetched copy that fails is not kept for a later try.
        if fetched {
            let _ = tokio::fs::remove_file(&path).await;
            let _ = tokio::fs::remove_file(&sum_file).await;
        }
        return Err(fail(why));
    }
    Ok(path)
}

/// The checksum must match, and its tag (when there is one, always for a
/// fetched copy) must be made with the current or a previous `APP_KEY`.
async fn check_sum(path: &Path, sum_file: &Path, fetched: bool) -> Result<(), String> {
    let Ok(expected) = tokio::fs::read_to_string(sum_file).await else {
        return Err("the backup has no .sha256 checksum; pass --unchecked to restore it anyway".into());
    };
    let want = expected.split_whitespace().next().unwrap_or_default().to_owned();
    if sha256_of(path).await.map_err(|e| e.to_string())? != want {
        return Err("the backup does not match its .sha256 checksum".into());
    }
    let tag = expected.lines().find_map(|l| l.trim().strip_prefix(majan_core::backup::TAG_PREFIX));
    let name = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
    let current = std::env::var("APP_KEY").unwrap_or_default();
    let previous = std::env::var("APP_PREVIOUS_KEYS").unwrap_or_default();
    let keys: Vec<&str> = std::iter::once(current.as_str()).chain(previous.split(',').map(str::trim)).collect();
    match tag {
        Some(t) if majan_core::backup::tag_ok(&keys, &name, &want, t) => Ok(()),
        Some(_) => Err("the backup was not made with this APP_KEY (its tag does not match)".into()),
        None if fetched => Err("the off-site backup has no tag; pass --unchecked if you trust the disk".into()),
        None => Ok(()),
    }
}

/// Restores a dump over the current database: objects in the dump are
/// dropped and recreated, in one transaction. Returns true for a backup made
/// before the rename to Majan: run the migrations after it.
pub async fn restore(path: &Path, pool: &sqlx::PgPool) -> laravel::Result<bool> {
    if let Some(name) = super::branches::current() {
        return Err(fail(format!(
            "this server runs branch `{name}`; restore into the main database, then make the branch again"
        )));
    }
    sqlx::raw_sql(sqlx::AssertSqlSafe(APP_ROLE_SQL))
        .execute(pool)
        .await
        .map_err(|e| fail(e.to_string()))?;
    let file = path.to_string_lossy().into_owned();
    let contents = run_output("pg_restore", &["--list", &file]).await?;
    let legacy = String::from_utf8_lossy(&contents).contains("asas_app");
    if legacy {
        sqlx::raw_sql(sqlx::AssertSqlSafe(LEGACY_ROLE_SQL))
            .execute(pool)
            .await
            .map_err(|e| fail(e.to_string()))?;
    }
    let db = pg_env()?
        .into_iter()
        .find(|(k, _)| *k == "PGDATABASE")
        .map(|(_, v)| v)
        .unwrap_or_default();
    // Only Majan's schemas are restored, even from a dump of the whole database.
    let mut schemas = own_schemas(pool).await?;
    let listed = String::from_utf8_lossy(&contents);
    for word in listed.split(|c: char| !(c.is_ascii_alphanumeric() || c == '_')) {
        if word.starts_with("majan_tenant_") && !schemas.iter().any(|s| s == word) {
            schemas.push(word.to_owned());
        }
    }
    let schemas = schema_args(&schemas);
    let mut args = vec![
        "--clean",
        "--if-exists",
        "--no-owner",
        "--single-transaction",
        "--exit-on-error",
    ];
    args.extend(schemas.iter().map(String::as_str));
    args.extend(["--dbname", &db, &file]);
    run("pg_restore", &args).await?;
    Ok(legacy)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decodes_url_parts() {
        assert_eq!(percent_decode("p%40ss%2Fword"), "p@ss/word");
        assert_eq!(percent_decode("plain"), "plain");
        assert_eq!(percent_decode("bad%zz%4"), "bad%zz%4");
    }
}
