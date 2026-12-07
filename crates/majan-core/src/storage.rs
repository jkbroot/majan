//! Multi-disk file storage.
//!
//! - Any number of named **disks**, each a local folder or an S3-compatible
//!   bucket. Ready presets: AWS S3, Cloudflare R2, Wasabi, MinIO, DigitalOcean
//!   Spaces, plus `custom` for any other S3-compatible endpoint.
//! - **Visibility** per disk and per folder rule: `public` files are served
//!   from the CDN/public URL; `private` files only through short-lived signed
//!   URLs issued after a permission check.
//! - **Folder rules** pick the disk and enforce size and MIME limits, e.g.
//!   `avatars/` → R2 public, max 2 MB, images only; `invoices/` → S3 private.
//! - Secrets are never stored in the database: disks reference env variables.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::error::{CoreError, CoreResult};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum Visibility {
    Public,
    #[default]
    Private,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum S3Provider {
    Aws,
    CloudflareR2,
    Wasabi,
    Minio,
    DigitalOcean,
    Custom,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "driver", rename_all = "snake_case")]
pub enum DiskDriver {
    Local {
        root: String,
        /// URL path the server serves the disk under, e.g. "/storage".
        /// Public local disks need one; private ones use it for signed URLs.
        #[serde(default)]
        mount: Option<String>,
    },
    S3 {
        provider: S3Provider,
        bucket: String,
        #[serde(default)]
        region: Option<String>,
        /// Required for `custom` and `minio`; for R2 use `account_id` instead.
        #[serde(default)]
        endpoint: Option<String>,
        /// Cloudflare account id (R2 only).
        #[serde(default)]
        account_id: Option<String>,
        /// Names of the env variables holding the credentials.
        access_key_env: String,
        secret_key_env: String,
    },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Disk {
    pub name: String,
    #[serde(flatten)]
    pub driver: DiskDriver,
    #[serde(default)]
    pub visibility: Visibility,
    /// Base URL for public files (CDN or bucket public domain).
    #[serde(default)]
    pub public_url: Option<String>,
    /// Folder prefix inside the bucket, useful when several apps share one.
    #[serde(default)]
    pub prefix: Option<String>,
}

/// Endpoint + region + addressing style a client needs for one disk.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct S3Endpoint {
    pub endpoint: Option<String>,
    pub region: String,
    pub path_style: bool,
}

impl Disk {
    pub fn s3_endpoint(&self) -> CoreResult<Option<S3Endpoint>> {
        let DiskDriver::S3 {
            provider,
            region,
            endpoint,
            account_id,
            ..
        } = &self.driver
        else {
            return Ok(None);
        };
        let need =
            |what: &str| CoreError::InvalidConfig(format!("disk `{}` needs {what}", self.name));
        let ep = match provider {
            S3Provider::Aws => S3Endpoint {
                endpoint: None,
                region: region.clone().unwrap_or_else(|| "us-east-1".into()),
                path_style: false,
            },
            S3Provider::CloudflareR2 => S3Endpoint {
                endpoint: Some(format!(
                    "https://{}.r2.cloudflarestorage.com",
                    account_id.as_deref().ok_or_else(|| need("account_id"))?
                )),
                region: "auto".into(),
                path_style: true,
            },
            S3Provider::Wasabi => {
                let r = region.clone().unwrap_or_else(|| "us-east-1".into());
                S3Endpoint {
                    endpoint: Some(format!("https://s3.{r}.wasabisys.com")),
                    region: r,
                    path_style: false,
                }
            }
            S3Provider::DigitalOcean => {
                let r = region.clone().ok_or_else(|| need("region"))?;
                S3Endpoint {
                    endpoint: Some(format!("https://{r}.digitaloceanspaces.com")),
                    region: r,
                    path_style: false,
                }
            }
            S3Provider::Minio | S3Provider::Custom => S3Endpoint {
                endpoint: Some(endpoint.clone().ok_or_else(|| need("endpoint"))?),
                region: region.clone().unwrap_or_else(|| "us-east-1".into()),
                path_style: true,
            },
        };
        if let Some(e) = &ep.endpoint {
            if !e.starts_with("https://")
                && !matches!(provider, S3Provider::Minio | S3Provider::Custom)
            {
                return Err(CoreError::InvalidConfig(format!(
                    "disk `{}` endpoint must use https",
                    self.name
                )));
            }
        }
        Ok(Some(ep))
    }
}

/// Upload rules for a folder prefix. The longest matching prefix wins.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FolderRule {
    pub folder: String,
    pub disk: String,
    #[serde(default)]
    pub visibility: Option<Visibility>,
    #[serde(default)]
    pub max_bytes: Option<u64>,
    /// e.g. ["image/*", "application/pdf"]. Empty = any.
    #[serde(default)]
    pub allowed_types: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct StorageConfig {
    pub default_disk: String,
    pub disks: BTreeMap<String, Disk>,
    #[serde(default)]
    pub rules: Vec<FolderRule>,
    /// Global upload cap.
    #[serde(default = "default_max")]
    pub max_bytes: u64,
    /// Lifetime of signed URLs for private files.
    #[serde(default = "default_ttl")]
    pub signed_url_ttl_seconds: u32,
}

fn default_max() -> u64 {
    50 * 1024 * 1024
}
fn default_ttl() -> u32 {
    300
}

/// Where and how one upload is stored.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Placement {
    pub disk: String,
    pub key: String,
    pub visibility: Visibility,
}

/// Content types that are never served inline from our domain (stored XSS).
const DANGEROUS_TYPES: &[&str] = &[
    "text/html",
    "image/svg+xml",
    "application/xhtml+xml",
    "text/javascript",
];

impl StorageConfig {
    pub fn validate(&self) -> CoreResult<()> {
        if !self.disks.contains_key(&self.default_disk) {
            return Err(CoreError::InvalidConfig(format!(
                "unknown default disk `{}`",
                self.default_disk
            )));
        }
        for (key, d) in &self.disks {
            if key != &d.name {
                return Err(CoreError::InvalidConfig(format!(
                    "disk `{key}` has name `{}`",
                    d.name
                )));
            }
            d.s3_endpoint()?;
            match &d.driver {
                DiskDriver::S3 { .. }
                    if d.visibility == Visibility::Public && d.public_url.is_none() =>
                {
                    return Err(CoreError::InvalidConfig(format!(
                        "public disk `{}` needs public_url",
                        d.name
                    )));
                }
                DiskDriver::Local { mount, root } => {
                    if root.contains("..") {
                        return Err(CoreError::InvalidConfig(format!(
                            "disk `{}` root cannot contain ..",
                            d.name
                        )));
                    }
                    let ok = mount.as_deref().is_none_or(|m| {
                        m.starts_with('/')
                            && m.len() > 1
                            && m.bytes().all(|b| {
                                b.is_ascii_lowercase()
                                    || b.is_ascii_digit()
                                    || b == b'/'
                                    || b == b'-'
                                    || b == b'_'
                            })
                    });
                    if !ok || (d.visibility == Visibility::Public && mount.is_none()) {
                        return Err(CoreError::InvalidConfig(format!(
                            "disk `{}` needs a valid mount path",
                            d.name
                        )));
                    }
                    if mount
                        .as_deref()
                        .is_some_and(|m| m == "/api" || m.starts_with("/api/"))
                    {
                        return Err(CoreError::InvalidConfig(
                            "a disk cannot be mounted under /api".into(),
                        ));
                    }
                }
                _ => {}
            }
        }
        for r in &self.rules {
            if let (Some(v), Some(d)) = (r.visibility, self.disks.get(&r.disk)) {
                if v != d.visibility {
                    return Err(CoreError::InvalidConfig(format!(
                        "rule `{}` asks for {v:?} files but disk `{}` is {:?}",
                        r.folder, d.name, d.visibility
                    )));
                }
            }
            if !self.disks.contains_key(&r.disk) {
                return Err(CoreError::InvalidConfig(format!(
                    "rule `{}` uses unknown disk `{}`",
                    r.folder, r.disk
                )));
            }
        }
        Ok(())
    }

    /// The disk used when content must not be public: the default disk if it is
    /// private, otherwise the first private disk.
    pub fn private_disk(&self) -> Option<&String> {
        let default = self
            .disks
            .get(&self.default_disk)
            .filter(|d| d.visibility == Visibility::Private);
        default.map(|d| &d.name).or_else(|| {
            self.disks
                .values()
                .find(|d| d.visibility == Visibility::Private)
                .map(|d| &d.name)
        })
    }

    /// Two local disks: `local` (private, signed URLs under /files) and `public` (/storage).
    pub fn default_local() -> Self {
        let disk = |name: &str, root: &str, mount: &str, visibility| Disk {
            name: name.into(),
            driver: DiskDriver::Local {
                root: root.into(),
                mount: Some(mount.into()),
            },
            visibility,
            public_url: None,
            prefix: None,
        };
        Self {
            default_disk: "local".into(),
            disks: [
                (
                    "local".to_owned(),
                    disk(
                        "local",
                        "storage/app/private",
                        "/files",
                        Visibility::Private,
                    ),
                ),
                (
                    "public".to_owned(),
                    disk(
                        "public",
                        "storage/app/public",
                        "/storage",
                        Visibility::Public,
                    ),
                ),
            ]
            .into(),
            rules: vec![],
            max_bytes: default_max(),
            signed_url_ttl_seconds: default_ttl(),
        }
    }

    /// Decides disk, object key and visibility for an upload, enforcing limits.
    /// `stored_name` must be server-generated (e.g. a UUID + extension).
    /// The largest file `folder` accepts, before its type is known (a
    /// resumable upload checks its declared length with this).
    pub fn max_bytes_for(&self, folder: &str) -> CoreResult<u64> {
        let folder = sanitize_folder(folder)?;
        Ok(self
            .rules
            .iter()
            .filter(|r| {
                folder == r.folder.trim_matches('/')
                    || folder.starts_with(&format!("{}/", r.folder.trim_matches('/')))
            })
            .max_by_key(|r| r.folder.len())
            .and_then(|r| r.max_bytes)
            .unwrap_or(self.max_bytes)
            .min(self.max_bytes))
    }

    pub fn place(
        &self,
        folder: &str,
        stored_name: &str,
        content_type: &str,
        size: u64,
    ) -> CoreResult<Placement> {
        let folder = sanitize_folder(folder)?;
        if stored_name.is_empty() || stored_name.contains('/') || stored_name.contains("..") {
            return Err(CoreError::InvalidValue {
                field: "file".into(),
                reason: "invalid name".into(),
            });
        }
        let rule = self
            .rules
            .iter()
            .filter(|r| {
                folder == r.folder.trim_matches('/')
                    || folder.starts_with(&format!("{}/", r.folder.trim_matches('/')))
            })
            .max_by_key(|r| r.folder.len());

        let max = rule
            .and_then(|r| r.max_bytes)
            .unwrap_or(self.max_bytes)
            .min(self.max_bytes);
        if size > max {
            return Err(CoreError::LimitExceeded(format!(
                "file larger than {max} bytes"
            )));
        }
        if let Some(r) = rule {
            if !r.allowed_types.is_empty()
                && !r
                    .allowed_types
                    .iter()
                    .any(|t| mime_matches(content_type, t))
            {
                return Err(CoreError::InvalidValue {
                    field: "file".into(),
                    reason: "file type not allowed".into(),
                });
            }
        }

        let mut disk_name = rule.map_or(&self.default_disk, |r| &r.disk);
        // Visibility belongs to the disk (bucket policy / public mount), so content
        // that a browser could execute is moved to a private disk instead.
        if DANGEROUS_TYPES.contains(&content_type)
            && self.disks[disk_name].visibility == Visibility::Public
        {
            disk_name = self.private_disk().ok_or_else(|| CoreError::InvalidValue {
                field: "file".into(),
                reason: "this file type needs a private disk".into(),
            })?;
        }
        let disk = &self.disks[disk_name];
        let visibility = disk.visibility;

        let mut key = String::new();
        if let Some(p) = &disk.prefix {
            key.push_str(p.trim_matches('/'));
            key.push('/');
        }
        if !folder.is_empty() {
            key.push_str(&folder);
            key.push('/');
        }
        key.push_str(stored_name);
        Ok(Placement {
            disk: disk_name.clone(),
            key,
            visibility,
        })
    }
}

fn sanitize_folder(folder: &str) -> CoreResult<String> {
    let parts: Vec<&str> = folder.split('/').filter(|p| !p.is_empty()).collect();
    for p in &parts {
        let ok = *p != "."
            && *p != ".."
            && p.bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_');
        if !ok {
            return Err(CoreError::InvalidValue {
                field: "folder".into(),
                reason: "invalid folder".into(),
            });
        }
    }
    // Places the server writes itself: variants and off-site backups.
    if parts
        .first()
        .is_some_and(|p| p.starts_with("_majan") || *p == crate::backup::REMOTE_DIR)
    {
        return Err(CoreError::InvalidValue {
            field: "folder".into(),
            reason: "this folder name is reserved".into(),
        });
    }
    Ok(parts.join("/"))
}

fn mime_matches(actual: &str, pattern: &str) -> bool {
    match pattern.strip_suffix("/*") {
        Some(major) => actual.split('/').next() == Some(major),
        None => actual == pattern,
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn folders_cannot_reach_reserved_places() {
        assert!(sanitize_folder("_majan/variants/5").is_err());
        assert!(sanitize_folder("/_majan_x").is_err());
        assert!(sanitize_folder("majan-backups").is_err());
        assert_eq!(sanitize_folder("photos/_majan").unwrap(), "photos/_majan");
        assert_eq!(sanitize_folder("a/b").unwrap(), "a/b");
    }

    fn config() -> StorageConfig {
        serde_json::from_value(json!({
            "default_disk": "s3",
            "disks": {
                "s3": {"name": "s3", "driver": "s3", "provider": "aws", "bucket": "b", "region": "me-south-1",
                       "access_key_env": "AWS_KEY", "secret_key_env": "AWS_SECRET"},
                "r2": {"name": "r2", "driver": "s3", "provider": "cloudflare_r2", "bucket": "media",
                       "account_id": "abc123", "access_key_env": "R2_KEY", "secret_key_env": "R2_SECRET",
                       "visibility": "public", "public_url": "https://cdn.example.com"},
                "wasabi": {"name": "wasabi", "driver": "s3", "provider": "wasabi", "bucket": "archive",
                           "region": "eu-central-1", "access_key_env": "W_KEY", "secret_key_env": "W_SECRET"}
            },
            "rules": [
                {"folder": "avatars", "disk": "r2", "max_bytes": 2000000, "allowed_types": ["image/*"]},
                {"folder": "archive", "disk": "wasabi"}
            ]
        }))
        .unwrap()
    }

    #[test]
    fn provider_presets() {
        let c = config();
        c.validate().unwrap();
        let r2 = c.disks["r2"].s3_endpoint().unwrap().unwrap();
        assert_eq!(
            r2.endpoint.as_deref(),
            Some("https://abc123.r2.cloudflarestorage.com")
        );
        assert_eq!(r2.region, "auto");
        let w = c.disks["wasabi"].s3_endpoint().unwrap().unwrap();
        assert_eq!(
            w.endpoint.as_deref(),
            Some("https://s3.eu-central-1.wasabisys.com")
        );
        assert_eq!(c.disks["s3"].s3_endpoint().unwrap().unwrap().endpoint, None);
    }

    #[test]
    fn routes_uploads_by_folder_rules() {
        let c = config();
        let p = c
            .place("avatars/2026", "a1.png", "image/png", 1000)
            .unwrap();
        assert_eq!(
            p,
            Placement {
                disk: "r2".into(),
                key: "avatars/2026/a1.png".into(),
                visibility: Visibility::Public
            }
        );
        let p = c
            .place("invoices", "i.pdf", "application/pdf", 1000)
            .unwrap();
        assert_eq!((p.disk.as_str(), p.visibility), ("s3", Visibility::Private));
        assert!(
            c.place("avatars", "a.pdf", "application/pdf", 10).is_err(),
            "type not allowed"
        );
        assert!(
            c.place("avatars", "a.png", "image/png", 3_000_000).is_err(),
            "too large"
        );
    }

    #[test]
    fn folder_caps_before_the_type_is_known() {
        let c = config();
        assert_eq!(c.max_bytes_for("avatars/2026").unwrap(), 2_000_000);
        assert_eq!(c.max_bytes_for("archive").unwrap(), c.max_bytes);
        assert_eq!(c.max_bytes_for("").unwrap(), c.max_bytes);
        assert!(c.max_bytes_for("../x").is_err());
    }

    #[test]
    fn blocks_path_traversal_and_inline_html() {
        let c = config();
        assert!(c.place("../etc", "x", "text/plain", 1).is_err());
        assert!(c.place("ok", "../x", "text/plain", 1).is_err());
        let p = c.place("avatars", "x.svg", "image/svg+xml", 10).unwrap();
        assert_eq!(
            (p.disk.as_str(), p.visibility),
            ("s3", Visibility::Private),
            "svg is moved off the public disk"
        );
    }

    #[test]
    fn default_local_config_is_valid() {
        let c = StorageConfig::default_local();
        c.validate().unwrap();
        assert_eq!(
            c.place("", "a.pdf", "application/pdf", 10).unwrap().disk,
            "local"
        );
    }

    #[test]
    fn local_mounts_are_validated() {
        let mut c = StorageConfig::default_local();
        if let DiskDriver::Local { mount, .. } = &mut c.disks.get_mut("public").unwrap().driver {
            *mount = Some("/api/x".into());
        }
        assert!(c.validate().is_err());
    }

    #[test]
    fn public_disk_needs_url() {
        let mut c = config();
        c.disks.get_mut("r2").unwrap().public_url = None;
        assert!(c.validate().is_err());
    }
}
