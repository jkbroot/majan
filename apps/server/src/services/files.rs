//! File library: upload to the disk chosen by the storage rules, record the
//! file in `majan_files`, and hand out URLs (public, or short-lived signed).
use majan_core::storage::Visibility;
use laravel::http::UploadedFile;
use laravel::storage;
use laravel::time::ToSpan;
use rand::RngCore;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sqlx::{AssertSqlSafe, Row};

use super::engine::Engine;

#[derive(Debug, Clone, Serialize, Deserialize, sqlx::FromRow)]
pub struct FileRow {
    pub id: i64,
    pub disk: String,
    pub key: String,
    pub visibility: String,
    pub original_name: String,
    pub content_type: String,
    pub size: i64,
    pub folder: String,
    pub uploaded_by: Option<String>,
    /// Focal point for `fit=cover`, as fractions of width and height.
    pub focal_x: Option<f64>,
    pub focal_y: Option<f64>,
}

impl FileRow {
    pub fn focal(&self) -> Option<majan_core::image::Focal> {
        majan_core::image::Focal::from_fractions(self.focal_x?, self.focal_y?)
    }
}

const COLUMNS: &str = "id, disk, key, visibility, original_name, content_type, size, folder, uploaded_by, \
                       focal_x::float8 AS focal_x, focal_y::float8 AS focal_y";

fn random_name(extension: &str) -> String {
    let mut bytes = [0u8; 16];
    rand::rng().fill_bytes(&mut bytes);
    format!("{}.{extension}", hex::encode(bytes))
}

/// Keeps a display name printable and short; it is never used as a path.
fn clean_display_name(name: &str) -> String {
    let cleaned: String = name.chars().filter(|c| !c.is_control() && *c != '/' && *c != '\\').take(200).collect();
    if cleaned.trim().is_empty() { "file".into() } else { cleaned.trim().to_owned() }
}

pub async fn upload(engine: &Engine, file: &UploadedFile, folder: &str, uploaded_by: &str) -> laravel::Result<FileRow> {
    let config = &super::settings::storage(engine).await?;
    // Type and extension come from the file's bytes, never from the client.
    let content_type = file.content_type().unwrap_or("application/octet-stream").to_owned();
    let extension = file.extension().unwrap_or("bin").to_owned();
    let stored = random_name(&extension);
    let placement = config
        .place(folder, &stored, &content_type, file.size())
        .map_err(crate::http::error::core)?;
    let (dir, name) = placement.key.rsplit_once('/').unwrap_or(("", placement.key.as_str()));
    file.store_as(dir, name).disk(&placement.disk).await?;

    let visibility = match placement.visibility {
        Visibility::Public => "public",
        Visibility::Private => "private",
    };
    let row = Record {
        placement: &placement,
        visibility,
        name: file.client_name(),
        content_type: &content_type,
        size: file.size(),
        folder,
        uploaded_by,
        tenant: super::tenancy::stamp(),
    };
    insert(engine, &row).await
}

struct Record<'a> {
    placement: &'a majan_core::storage::Placement,
    visibility: &'a str,
    name: &'a str,
    content_type: &'a str,
    size: u64,
    folder: &'a str,
    uploaded_by: &'a str,
    tenant: Option<i64>,
}

async fn insert(engine: &Engine, r: &Record<'_>) -> laravel::Result<FileRow> {
    sqlx::query_as::<_, FileRow>(AssertSqlSafe(format!(
        "INSERT INTO majan_files (disk, key, visibility, original_name, content_type, size, folder, uploaded_by, tenant_id, created_at, updated_at)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, now(), now()) RETURNING {COLUMNS}"
    )))
    .bind(&r.placement.disk)
    .bind(&r.placement.key)
    .bind(r.visibility)
    .bind(clean_display_name(r.name))
    .bind(r.content_type)
    .bind(r.size as i64)
    .bind(r.folder.trim_matches('/'))
    .bind(r.uploaded_by)
    .bind(r.tenant)
    .fetch_one(engine.pool())
    .await
    .map_err(|e| laravel::Error::msg(e.to_string()))
}

/// Stores a finished local file (a resumable upload) like [`upload`]: the
/// type comes from its bytes, the disk and limits from the storage rules.
/// The local file is left in place for the caller to remove.
pub async fn store_local(
    engine: &Engine,
    path: &std::path::Path,
    name: &str,
    folder: &str,
    uploaded_by: &str,
    tenant: Option<i64>,
) -> laravel::Result<FileRow> {
    let config = &super::settings::storage(engine).await?;
    let size = tokio::fs::metadata(path)
        .await
        .map_err(|e| laravel::Error::msg(e.to_string()))?
        .len();
    let kind = infer::get_from_path(path).map_err(|e| laravel::Error::msg(e.to_string()))?;
    let content_type = kind.map(|k| k.mime_type()).unwrap_or("application/octet-stream");
    let extension = kind.map(|k| k.extension()).unwrap_or("bin");
    let stored = random_name(extension);
    let placement = config
        .place(folder, &stored, content_type, size)
        .map_err(crate::http::error::core)?;
    let source = tokio::fs::File::open(path)
        .await
        .map_err(|e| laravel::Error::msg(e.to_string()))?;
    let stream = futures::stream::unfold(source, |mut f| async move {
        use tokio::io::AsyncReadExt;
        let mut buf = vec![0u8; 256 * 1024];
        match f.read(&mut buf).await {
            Ok(0) => None,
            Ok(n) => {
                buf.truncate(n);
                Some((Ok::<_, std::io::Error>(bytes::Bytes::from(buf)), f))
            }
            Err(e) => Some((Err(e), f)),
        }
    });
    storage::disk(&placement.disk)?
        .write_stream(&placement.key, stream)
        .await?;
    let visibility = match placement.visibility {
        Visibility::Public => "public",
        Visibility::Private => "private",
    };
    let row = Record {
        placement: &placement,
        visibility,
        name,
        content_type,
        size,
        folder,
        uploaded_by,
        tenant,
    };
    match insert(engine, &row).await {
        Ok(r) => Ok(r),
        Err(e) => {
            // Never leave an object without its row.
            let _ = storage::disk(&placement.disk)?.delete(&placement.key).await;
            Err(e)
        }
    }
}

/// Public files get their permanent URL; private ones a signed URL that expires.
pub async fn url(file: &FileRow) -> laravel::Result<String> {
    let disk = storage::disk(&file.disk)?;
    if file.visibility == "public" {
        return disk.url(&file.key).await;
    }
    let ttl = super::settings::storage(super::engine::shared()?).await?.signed_url_ttl_seconds as i64;
    disk.temporary_url(&file.key, ttl.seconds()).await
}

pub async fn with_url(file: FileRow) -> laravel::Result<Value> {
    let url = url(&file).await?;
    let ttl = super::settings::storage(super::engine::shared()?).await?.signed_url_ttl_seconds as i64;
    let asset = super::assets::asset_path(&file, ttl)?;
    let mut v = serde_json::to_value(&file).map_err(|e| laravel::Error::msg(e.to_string()))?;
    v["url"] = Value::String(url);
    // Images: `asset` plus `width=…` (after `?` or `&`) gives a resized copy.
    v["asset"] = asset.map(Value::String).unwrap_or(Value::Null);
    Ok(v)
}

pub async fn find(engine: &Engine, id: i64) -> laravel::Result<Option<FileRow>> {
    // Tenants only see their own files; $2 is NULL for platform and single installs.
    sqlx::query_as::<_, FileRow>(AssertSqlSafe(format!("SELECT {COLUMNS} FROM majan_files WHERE id = $1 AND ($2::bigint IS NULL OR tenant_id = $2)")))
        .bind(id)
        .bind(super::tenancy::current_tenant())
        .fetch_optional(engine.pool())
        .await
        .map_err(|e| laravel::Error::msg(e.to_string()))
}

pub struct ListOptions {
    pub search: Option<String>,
    pub folder: Option<String>,
    /// e.g. "image" for image/*.
    pub kind: Option<String>,
    pub limit: i64,
    pub offset: i64,
}

pub async fn list(engine: &Engine, o: &ListOptions) -> laravel::Result<(Vec<FileRow>, i64)> {
    let like = o.search.as_deref().map(|s| format!("%{}%", s.replace('\\', "\\\\").replace('%', "\\%").replace('_', "\\_")));
    let kind = o.kind.as_deref().map(|k| format!("{}/%", k.replace(['%', '_', '\\'], "")));
    let filter = "($1::text IS NULL OR original_name ILIKE $1)
                  AND ($2::text IS NULL OR folder = $2)
                  AND ($3::text IS NULL OR content_type LIKE $3)
                  AND ($6::bigint IS NULL OR tenant_id = $6)";
    let tenant = super::tenancy::current_tenant();
    let rows = sqlx::query_as::<_, FileRow>(AssertSqlSafe(format!(
        "SELECT {COLUMNS} FROM majan_files WHERE {filter} ORDER BY id DESC LIMIT $4 OFFSET $5"
    )))
    .bind(&like)
    .bind(&o.folder)
    .bind(&kind)
    .bind(o.limit)
    .bind(o.offset)
    .bind(tenant)
    .fetch_all(engine.pool())
    .await
    .map_err(|e| laravel::Error::msg(e.to_string()))?;
    let total: i64 = sqlx::query(AssertSqlSafe(format!("SELECT COUNT(*) FROM majan_files WHERE {}", filter.replace("$6", "$4"))))
        .bind(&like)
        .bind(&o.folder)
        .bind(&kind)
        .bind(tenant)
        .fetch_one(engine.pool())
        .await
        .map_err(|e| laravel::Error::msg(e.to_string()))?
        .get(0);
    Ok((rows, total))
}

/// What a file update may change; absent keys keep their value.
#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Change {
    pub original_name: Option<String>,
    /// `{x, y}` fractions of width and height, or `null` to clear it.
    #[serde(default, deserialize_with = "some_or_null")]
    pub focal: Option<Option<FocalPoint>>,
}

#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FocalPoint {
    pub x: f64,
    pub y: f64,
}

/// Tells "key absent" (`None`) from "key is null" (`Some(None)`).
fn some_or_null<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Option<Option<FocalPoint>>, D::Error> {
    Option::<FocalPoint>::deserialize(d).map(Some)
}

pub async fn update(engine: &Engine, id: i64, change: &Change) -> laravel::Result<Option<FileRow>> {
    let focal = match change.focal {
        Some(Some(p)) => {
            let f = majan_core::image::Focal::from_fractions(p.x, p.y)
                .ok_or_else(|| laravel::abort_with(422, "focal x and y must be between 0 and 1"))?;
            Some(Some((f.x as f64 / 1000.0, f.y as f64 / 1000.0)))
        }
        Some(None) => Some(None),
        None => None,
    };
    if change.original_name.is_none() && focal.is_none() {
        laravel::abort!(422, "nothing to change");
    }
    if let Some(Some(_)) = focal
        && let Some(row) = find(engine, id).await?
        && !majan_core::image::is_transformable(&row.content_type)
    {
        laravel::abort!(422, "only images have a focal point");
    }
    // $4 tells whether the focal point changes; $5/$6 are its new value (NULL clears).
    sqlx::query_as::<_, FileRow>(AssertSqlSafe(format!(
        "UPDATE majan_files SET original_name = COALESCE($2, original_name),
                focal_x = CASE WHEN $4 THEN $5::numeric ELSE focal_x END,
                focal_y = CASE WHEN $4 THEN $6::numeric ELSE focal_y END,
                updated_at = now()
         WHERE id = $1 AND ($3::bigint IS NULL OR tenant_id = $3) RETURNING {COLUMNS}"
    )))
    .bind(id)
    .bind(change.original_name.as_deref().map(clean_display_name))
    .bind(super::tenancy::current_tenant())
    .bind(focal.is_some())
    .bind(focal.flatten().map(|f| f.0))
    .bind(focal.flatten().map(|f| f.1))
    .fetch_optional(engine.pool())
    .await
    .map_err(|e| laravel::Error::msg(e.to_string()))
}

/// Puts new content behind an existing file: same id (so every item that
/// uses it follows), new stored object placed by the folder's rules, new
/// type and name, no focal point. The old object and its variants go after
/// the row points at the new one; a concurrent replace loses with 409.
pub async fn replace(engine: &Engine, old: &FileRow, file: &UploadedFile) -> laravel::Result<FileRow> {
    let config = &super::settings::storage(engine).await?;
    let content_type = file.content_type().unwrap_or("application/octet-stream").to_owned();
    let stored = random_name(file.extension().unwrap_or("bin"));
    let placement = config
        .place(&old.folder, &stored, &content_type, file.size())
        .map_err(crate::http::error::core)?;
    let (dir, name) = placement.key.rsplit_once('/').unwrap_or(("", placement.key.as_str()));
    file.store_as(dir, name).disk(&placement.disk).await?;
    let visibility = match placement.visibility {
        Visibility::Public => "public",
        Visibility::Private => "private",
    };
    let updated = sqlx::query_as::<_, FileRow>(AssertSqlSafe(format!(
        "UPDATE majan_files SET disk = $3, key = $4, visibility = $5, content_type = $6, size = $7, original_name = $8,
                focal_x = NULL, focal_y = NULL, updated_at = now()
         WHERE id = $1 AND key = $2 AND ($9::bigint IS NULL OR tenant_id = $9) RETURNING {COLUMNS}"
    )))
    .bind(old.id)
    .bind(&old.key)
    .bind(&placement.disk)
    .bind(&placement.key)
    .bind(visibility)
    .bind(&content_type)
    .bind(file.size() as i64)
    .bind(clean_display_name(file.client_name()))
    .bind(super::tenancy::current_tenant())
    .fetch_optional(engine.pool())
    .await;
    let new_disk = storage::disk(&placement.disk)?;
    let row = match updated {
        Ok(Some(row)) => row,
        Ok(None) => {
            let _ = new_disk.delete(&placement.key).await;
            laravel::abort!(409, "the file changed meanwhile; try again");
        }
        Err(e) => {
            let _ = new_disk.delete(&placement.key).await;
            return Err(laravel::Error::msg(e.to_string()));
        }
    };
    // A branch may share the uploads volume with its parent: rows move,
    // stored objects stay.
    if super::branches::current().is_some() {
        tracing::info!(key = %old.key, "branch: replaced object kept on the disk");
        return Ok(row);
    }
    let old_disk = storage::disk(&old.disk)?;
    if let Err(e) = old_disk.delete(&old.key).await {
        tracing::warn!(error = %e, key = %old.key, "replaced object could not be deleted");
    }
    let variants = majan_core::image::variants_dir(old.id);
    if old_disk.directory_exists(&variants).await.unwrap_or(false)
        && let Err(e) = old_disk.delete_directory(&variants).await
    {
        tracing::warn!(error = %e, dir = %variants, "image variants could not be deleted");
    }
    Ok(row)
}

/// Deletes the row first (foreign keys clear references), then the stored object.
pub async fn delete(engine: &Engine, file: &FileRow) -> laravel::Result<()> {
    sqlx::query("DELETE FROM majan_files WHERE id = $1")
        .bind(file.id)
        .execute(engine.pool())
        .await
        .map_err(|e| laravel::Error::msg(e.to_string()))?;
    // A branch may share the uploads volume with its parent.
    if super::branches::current().is_some() {
        tracing::info!(key = %file.key, "branch: deleted file's object kept on the disk");
        return Ok(());
    }
    let disk = storage::disk(&file.disk)?;
    if let Err(e) = disk.delete(&file.key).await {
        tracing::warn!(error = %e, key = %file.key, "stored object could not be deleted");
    }
    // Resized copies would otherwise outlive the original.
    let variants = majan_core::image::variants_dir(file.id);
    if disk.directory_exists(&variants).await.unwrap_or(false)
        && let Err(e) = disk.delete_directory(&variants).await
    {
        tracing::warn!(error = %e, dir = %variants, "image variants could not be deleted");
    }
    Ok(())
}
