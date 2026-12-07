//! Off-server copies of database backups: which disk may hold them, how
//! their objects are named, and which old copies are removed.
//!
//! A dump holds every row of every tenant, password hashes included, so it
//! may only go to a private disk. The disk is named, never described: its
//! endpoint and credentials stay in the install profile and the environment.

use crate::error::{CoreError, CoreResult};
use crate::storage::{StorageConfig, Visibility};

/// Folder on the off-site disk that holds the copies. The disk may hold
/// other files too (uploads), so nothing outside it is ever listed or removed.
pub const REMOTE_DIR: &str = "majan-backups";

fn bad(msg: impl Into<String>) -> CoreError {
    CoreError::InvalidConfig(msg.into())
}

/// A backup file name as `create` writes it: `majan-YYYYMMDD-HHMMSS.dump`.
/// Only such names are fetched from or removed on the off-site disk.
pub fn valid_name(name: &str) -> bool {
    let Some(stamp) = name.strip_prefix("majan-").and_then(|r| r.strip_suffix(".dump")) else {
        return false;
    };
    let b = stamp.as_bytes();
    b.len() == 15 && b[8] == b'-' && b.iter().enumerate().all(|(i, c)| i == 8 || c.is_ascii_digit())
}

/// Object key of a backup (or of its `.sha256`) on the off-site disk.
pub fn remote_key(name: &str) -> String {
    format!("{REMOTE_DIR}/{name}")
}

/// The backup name of a listed object key, when it is a dump this module
/// wrote (`majan-backups/majan-…dump`); checksums and anything else are skipped.
pub fn listed_name(key: &str) -> Option<&str> {
    let name = key.strip_prefix(REMOTE_DIR)?.strip_prefix('/')?;
    valid_name(name).then_some(name)
}

/// Whether `disk` may hold off-site backups: a disk of the profile that is
/// private and has no public URL. A private disk's files are served only
/// through signed URLs, which are made for file rows, never for backups.
/// Local disks are allowed (a mounted network share), but then the copy is
/// only as far away as that mount.
pub fn check_disk(storage: &StorageConfig, disk: &str) -> CoreResult<()> {
    let Some(d) = storage.disks.get(disk) else {
        return Err(bad(format!("unknown disk `{disk}`")));
    };
    if d.visibility == Visibility::Public || d.public_url.is_some() {
        return Err(bad(format!(
            "disk `{disk}` is public; backups hold every row and need a private disk"
        )));
    }
    Ok(())
}

/// The copies to remove so that only the newest `keep` stay. Names carry a
/// UTC timestamp, so they sort by age.
pub fn to_prune<'a>(names: &[&'a str], keep: usize) -> Vec<&'a str> {
    let mut valid: Vec<&str> = names.iter().copied().filter(|n| valid_name(n)).collect();
    valid.sort_unstable();
    valid.dedup();
    let extra = valid.len().saturating_sub(keep);
    valid.into_iter().take(extra).collect()
}

/// Prefix of the tag line in a `.sha256` file.
pub const TAG_PREFIX: &str = "hmac-sha256:";

fn mac(app_key: &str, name: &str, sum: &str) -> hmac::Hmac<sha2::Sha256> {
    use hmac::Mac;
    use sha2::Digest;
    let key = sha2::Sha256::digest(format!("majan-backup:{app_key}").as_bytes());
    let mut m = <hmac::Hmac<sha2::Sha256> as Mac>::new_from_slice(&key).expect("any key length");
    m.update(format!("{name}:{sum}").as_bytes());
    m
}

/// The tag written under the checksum: an HMAC of the name and checksum with
/// a key derived from `APP_KEY`, so a dump placed on the backup disk by
/// someone without the key is refused.
pub fn tag(app_key: &str, name: &str, sum: &str) -> String {
    use hmac::Mac;
    let bytes = mac(app_key, name, sum).finalize().into_bytes();
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// Constant-time check of a tag against the current and previous keys.
pub fn tag_ok(keys: &[&str], name: &str, sum: &str, tag: &str) -> bool {
    use hmac::Mac;
    let Some(raw) = (0..tag.len())
        .step_by(2)
        .map(|i| tag.get(i..i + 2).and_then(|h| u8::from_str_radix(h, 16).ok()))
        .collect::<Option<Vec<u8>>>()
    else {
        return false;
    };
    keys.iter()
        .filter(|k| k.len() >= 16)
        .any(|k| mac(k, name, sum).verify_slice(&raw).is_ok())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tags_need_the_key() {
        let t = tag("base64:first-key-0123456789", "majan-20270101-000000.dump", "abc");
        assert!(tag_ok(
            &["base64:first-key-0123456789"],
            "majan-20270101-000000.dump",
            "abc",
            &t
        ));
        assert!(tag_ok(
            &["base64:new-key-0123456789", "base64:first-key-0123456789"],
            "majan-20270101-000000.dump",
            "abc",
            &t
        ));
        assert!(!tag_ok(
            &["base64:other-key-0123456789"],
            "majan-20270101-000000.dump",
            "abc",
            &t
        ));
        assert!(!tag_ok(
            &["base64:first-key-0123456789"],
            "majan-20270101-000000.dump",
            "abd",
            &t
        ));
        assert!(!tag_ok(
            &["base64:first-key-0123456789"],
            "majan-20270101-000000.dump",
            "abc",
            "zz"
        ));
        assert!(!tag_ok(&["short"], "majan-20270101-000000.dump", "abc", &t));
    }
    use serde_json::json;

    fn storage() -> StorageConfig {
        serde_json::from_value(json!({
            "default_disk": "local",
            "disks": {
                "local": {"name": "local", "driver": "local", "root": "storage/app/private"},
                "public": {"name": "public", "driver": "local", "root": "storage/app/public", "mount": "/storage", "visibility": "public"},
                "served": {"name": "served", "driver": "local", "root": "storage/app/served", "mount": "/served"},
                "vault": {"name": "vault", "driver": "s3", "provider": "minio", "bucket": "b", "endpoint": "http://minio:9000",
                          "access_key_env": "K", "secret_key_env": "S"},
                "cdn": {"name": "cdn", "driver": "s3", "provider": "minio", "bucket": "c", "endpoint": "http://minio:9000",
                        "access_key_env": "K", "secret_key_env": "S", "visibility": "public", "public_url": "https://cdn.example.com"}
            }
        }))
        .unwrap()
    }

    #[test]
    fn names() {
        assert!(valid_name("majan-20261207-031500.dump"));
        for n in [
            "majan-20261207-031500.dump.sha256",
            "asas-20261207-031500.dump",
            "majan-2026120-0315000.dump",
            "majan-20261207_031500.dump",
            "majan-20261207-03150a.dump",
            "../majan-20261207-031500.dump",
            "majan-20261207-031500.dump/..",
            "",
        ] {
            assert!(!valid_name(n), "{n}");
        }
        assert_eq!(
            remote_key("majan-20261207-031500.dump"),
            "majan-backups/majan-20261207-031500.dump"
        );
        assert_eq!(
            listed_name("majan-backups/majan-20261207-031500.dump"),
            Some("majan-20261207-031500.dump")
        );
        assert_eq!(listed_name("majan-backups/majan-20261207-031500.dump.sha256"), None);
        assert_eq!(listed_name("uploads/majan-20261207-031500.dump"), None);
        assert_eq!(listed_name("majan-backups/x/majan-20261207-031500.dump"), None);
    }

    #[test]
    fn disks() {
        let s = storage();
        assert!(check_disk(&s, "vault").is_ok());
        assert!(check_disk(&s, "local").is_ok());
        assert!(check_disk(&s, "public").is_err());
        assert!(check_disk(&s, "served").is_ok());
        assert!(check_disk(&s, "cdn").is_err());
        assert!(check_disk(&s, "nope").is_err());
    }

    #[test]
    fn prune() {
        let names = [
            "majan-20261203-000000.dump",
            "majan-20261201-000000.dump",
            "notes.txt",
            "majan-20261202-000000.dump",
        ];
        assert_eq!(to_prune(&names, 2), vec!["majan-20261201-000000.dump"]);
        assert_eq!(to_prune(&names, 5), Vec::<&str>::new());
        assert_eq!(to_prune(&names, 0).len(), 3);
    }
}
