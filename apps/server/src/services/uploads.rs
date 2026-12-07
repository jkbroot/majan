//! Resumable uploads (tus 1.0.0) for panel admins. The bytes wait in a local
//! scratch file (`MAJAN_UPLOAD_PARTS_DIR`, default `storage/app/_majan/uploads`),
//! so one upload must reach the same server node; the row in `majan_uploads`
//! says who may continue it and how far it got. A finished upload is stored
//! through [`files::store_local`], under the same rules as a normal upload.
use std::collections::{BTreeMap, HashSet};
use std::path::PathBuf;
use std::sync::Mutex;

use futures::StreamExt;
use majan_core::resumable::{self, ChunkError};
use rand::RngCore;
use tokio::io::{AsyncSeekExt, AsyncWriteExt};

use super::engine::Engine;
use super::files;

#[derive(Debug, Clone, sqlx::FromRow)]
pub struct Upload {
    pub id: String,
    pub owner: String,
    pub tenant_id: Option<i64>,
    pub folder: String,
    pub name: String,
    pub length: i64,
    pub received: i64,
    pub file_id: Option<i64>,
}

const COLUMNS: &str = "id, owner, tenant_id, folder, name, length, received, file_id";

fn db(e: sqlx::Error) -> laravel::Error {
    laravel::Error::msg(e.to_string())
}

fn io(e: std::io::Error) -> laravel::Error {
    laravel::Error::msg(e.to_string())
}

fn dir() -> PathBuf {
    std::env::var("MAJAN_UPLOAD_PARTS_DIR")
        .ok()
        .filter(|d| !d.trim().is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("storage/app/_majan/uploads"))
}

/// Ids are 32 lowercase hex characters made here; anything else is unknown.
pub fn valid_id(id: &str) -> bool {
    id.len() == 32 && id.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

fn part(id: &str) -> PathBuf {
    dir().join(format!("{id}.part"))
}

/// Uploads with a request writing to them right now (this node only).
static BUSY: Mutex<Option<HashSet<String>>> = Mutex::new(None);

struct Busy(String);

impl Busy {
    fn take(id: &str) -> Option<Busy> {
        let mut set = BUSY.lock().ok()?;
        set.get_or_insert_with(HashSet::new)
            .insert(id.to_owned())
            .then(|| Busy(id.to_owned()))
    }
}

impl Drop for Busy {
    fn drop(&mut self) {
        if let Ok(mut set) = BUSY.lock()
            && let Some(set) = set.as_mut()
        {
            set.remove(&self.0);
        }
    }
}

/// Starts an upload of `length` bytes. `meta` may name the file (`filename`)
/// and the library folder (`folder`); neither decides the type or the disk.
pub async fn create(
    engine: &Engine,
    owner: &str,
    length: u64,
    meta: &BTreeMap<String, String>,
) -> laravel::Result<String> {
    let folder = meta
        .get("folder")
        .map(|f| f.trim_matches('/').to_owned())
        .unwrap_or_default();
    if folder.len() > 255 {
        laravel::abort!(422, "folder name too long");
    }
    let name: String = meta
        .get("filename")
        .or_else(|| meta.get("name"))
        .map(String::as_str)
        .unwrap_or("file")
        .chars()
        .take(200)
        .collect();
    let config = super::settings::storage(engine).await?;
    let max = config.max_bytes_for(&folder).map_err(crate::http::error::core)?;
    if length > max {
        laravel::abort!(413, format!("file larger than {max} bytes"));
    }
    purge_expired(engine).await;

    let tenant = super::tenancy::stamp();
    // Unfinished uploads per account: how many, and how many bytes they may
    // still claim. Checked and inserted under a per-account lock, so parallel
    // requests cannot all pass the check.
    let mut tx = engine.pool().begin().await.map_err(db)?;
    sqlx::query("SELECT pg_advisory_xact_lock(hashtext('majan_uploads:' || $1))")
        .bind(owner)
        .execute(&mut *tx)
        .await
        .map_err(db)?;
    let (count, parked): (i64, i64) = sqlx::query_as(
        "SELECT count(*), COALESCE(sum(length), 0)::bigint FROM majan_uploads
         WHERE owner = $1 AND file_id IS NULL AND expires_at > now()",
    )
    .bind(owner)
    .fetch_one(&mut *tx)
    .await
    .map_err(db)?;
    if count >= resumable::MAX_ACTIVE {
        laravel::abort!(429, "too many unfinished uploads; finish or cancel some first");
    }
    if parked as u64 + length > config.max_bytes.saturating_mul(2) {
        laravel::abort!(429, "too many bytes in unfinished uploads; finish or cancel some first");
    }

    let mut raw = [0u8; 16];
    rand::rng().fill_bytes(&mut raw);
    let id = hex::encode(raw);
    tokio::fs::create_dir_all(dir()).await.map_err(io)?;
    tokio::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(part(&id))
        .await
        .map_err(io)?;
    let inserted = sqlx::query(
        "INSERT INTO majan_uploads (id, owner, tenant_id, folder, name, length, expires_at)
         VALUES ($1, $2, $3, $4, $5, $6, now() + make_interval(hours => $7::int))",
    )
    .bind(&id)
    .bind(owner)
    .bind(tenant)
    .bind(&folder)
    .bind(&name)
    .bind(length as i64)
    .bind(resumable::EXPIRY_HOURS as i32)
    .execute(&mut *tx)
    .await;
    let inserted = match inserted {
        Ok(_) => tx.commit().await,
        Err(e) => Err(e),
    };
    if let Err(e) = inserted {
        let _ = tokio::fs::remove_file(part(&id)).await;
        return Err(db(e));
    }
    Ok(id)
}

/// The caller's upload: same owner and tenant, not expired.
pub async fn find(engine: &Engine, id: &str, owner: &str) -> laravel::Result<Option<Upload>> {
    if !valid_id(id) {
        return Ok(None);
    }
    sqlx::query_as::<_, Upload>(sqlx::AssertSqlSafe(format!(
        "SELECT {COLUMNS} FROM majan_uploads
         WHERE id = $1 AND owner = $2 AND tenant_id IS NOT DISTINCT FROM $3 AND expires_at > now()"
    )))
    .bind(id)
    .bind(owner)
    .bind(super::tenancy::stamp())
    .fetch_optional(engine.pool())
    .await
    .map_err(db)
}

pub enum Appended {
    /// Bytes received so far.
    Partial(u64),
    /// The last chunk arrived and the file is in the library.
    Done(i64),
}

/// Appends one `PATCH` body at `offset`. Bytes are counted as they arrive;
/// a body that would pass the declared length is refused and dropped.
pub async fn append(engine: &Engine, up: &Upload, offset: u64, body: axum::body::Body) -> laravel::Result<Appended> {
    if up.file_id.is_some() {
        laravel::abort!(409, "this upload is already complete");
    }
    let Some(_busy) = Busy::take(&up.id) else {
        laravel::abort!(423, "another request is writing to this upload");
    };
    // Re-read under the guard: another request may have just finished.
    let received: i64 = sqlx::query_scalar("SELECT received FROM majan_uploads WHERE id = $1 AND file_id IS NULL")
        .bind(&up.id)
        .fetch_optional(engine.pool())
        .await
        .map_err(db)?
        .ok_or_else(|| laravel::abort_with(409, "this upload is already complete"))?;
    let (length, received) = (up.length as u64, received as u64);
    if resumable::next_offset(length, received, offset, 0) == Err(ChunkError::Mismatch) {
        laravel::abort!(409, format!("Upload-Offset must be {received}"));
    }

    let path = part(&up.id);
    let mut file = tokio::fs::OpenOptions::new()
        .write(true)
        .open(&path)
        .await
        .map_err(|_| laravel::abort_with(410, "the upload's data is gone; start again"))?;
    // Drop anything a failed request left after the last counted byte.
    file.set_len(received).await.map_err(io)?;
    file.seek(std::io::SeekFrom::End(0)).await.map_err(io)?;

    let mut written: u64 = 0;
    let mut stream = body.into_data_stream();
    let failure = loop {
        match stream.next().await {
            None => break None,
            Some(Err(_)) => break Some(laravel::abort_with(400, "the upload was interrupted or too large")),
            Some(Ok(chunk)) => {
                if resumable::next_offset(length, received, received, written + chunk.len() as u64).is_err() {
                    break Some(laravel::abort_with(413, "the chunk goes past Upload-Length"));
                }
                if let Err(e) = file.write_all(&chunk).await {
                    break Some(io(e));
                }
                written += chunk.len() as u64;
            }
        }
    };
    if let Some(e) = failure {
        let _ = file.set_len(received).await;
        return Err(e);
    }
    file.flush().await.map_err(io)?;
    file.sync_data().await.map_err(io)?;
    drop(file);

    let now = received + written;
    let moved =
        sqlx::query("UPDATE majan_uploads SET received = $2 WHERE id = $1 AND received = $3 AND file_id IS NULL")
            .bind(&up.id)
            .bind(now as i64)
            .bind(received as i64)
            .execute(engine.pool())
            .await
            .map_err(db)?
            .rows_affected();
    if moved == 0 {
        laravel::abort!(409, "the upload changed; ask for its offset again");
    }
    if now < length {
        return Ok(Appended::Partial(now));
    }

    match files::store_local(engine, &path, &up.name, &up.folder, &up.owner, up.tenant_id).await {
        Ok(row) => {
            sqlx::query("UPDATE majan_uploads SET file_id = $2 WHERE id = $1")
                .bind(&up.id)
                .bind(row.id)
                .execute(engine.pool())
                .await
                .map_err(db)?;
            let _ = tokio::fs::remove_file(&path).await;
            Ok(Appended::Done(row.id))
        }
        Err(e) => {
            // Refused by the storage rules (type, size): nothing to resume.
            remove(engine, &up.id).await;
            Err(e)
        }
    }
}

/// Cancels an unfinished upload (tus termination).
pub async fn cancel(engine: &Engine, up: &Upload) -> laravel::Result<()> {
    let Some(_busy) = Busy::take(&up.id) else {
        laravel::abort!(423, "another request is writing to this upload");
    };
    remove(engine, &up.id).await;
    Ok(())
}

async fn remove(engine: &Engine, id: &str) {
    if let Err(e) = sqlx::query("DELETE FROM majan_uploads WHERE id = $1")
        .bind(id)
        .execute(engine.pool())
        .await
    {
        tracing::warn!(error = %e, "could not delete an upload row");
    }
    let _ = tokio::fs::remove_file(part(id)).await;
}

/// Drops expired uploads and scratch files that lost their row (a deleted
/// tenant, a crash between steps). Best effort.
pub async fn purge_expired(engine: &Engine) {
    let gone: Vec<String> = sqlx::query_scalar("DELETE FROM majan_uploads WHERE expires_at < now() RETURNING id")
        .fetch_all(engine.pool())
        .await
        .unwrap_or_default();
    for id in gone {
        let _ = tokio::fs::remove_file(part(&id)).await;
    }
    let Ok(mut entries) = tokio::fs::read_dir(dir()).await else {
        return;
    };
    let max_age = std::time::Duration::from_secs((resumable::EXPIRY_HOURS as u64 + 1) * 3600);
    while let Ok(Some(entry)) = entries.next_entry().await {
        let old = entry
            .metadata()
            .await
            .ok()
            .and_then(|m| m.modified().ok())
            .and_then(|t| t.elapsed().ok())
            .is_some_and(|age| age > max_age);
        if old {
            let _ = tokio::fs::remove_file(entry.path()).await;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_are_our_own_hex() {
        assert!(valid_id("0123456789abcdef0123456789abcdef"));
        assert!(!valid_id("0123456789ABCDEF0123456789abcdef"));
        assert!(!valid_id("../../etc/passwd"));
        assert!(!valid_id("0123456789abcdef0123456789abcde"));
    }

    #[test]
    fn one_writer_per_upload() {
        let a = Busy::take("u1").unwrap();
        assert!(Busy::take("u1").is_none());
        assert!(Busy::take("u2").is_some());
        drop(a);
        assert!(Busy::take("u1").is_some());
    }
}
