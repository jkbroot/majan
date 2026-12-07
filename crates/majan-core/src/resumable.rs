//! Resumable uploads (tus 1.0.0 core, with the creation and termination
//! extensions): header rules only. The server keeps the bytes and the state.
//!
//! The client declares the whole length up front (`Upload-Length`; deferred
//! lengths are refused), then sends chunks with `PATCH` at the offset the
//! server reports. Metadata never decides the stored type, disk or name.

use std::collections::BTreeMap;

use base64::Engine as _;

use crate::error::{CoreError, CoreResult};

pub const TUS_VERSION: &str = "1.0.0";
pub const TUS_EXTENSIONS: &str = "creation,termination";
/// Content type of every `PATCH` body.
pub const PATCH_CONTENT_TYPE: &str = "application/offset+octet-stream";
/// Largest body of one `PATCH`.
pub const MAX_CHUNK_BYTES: u64 = 16 * 1024 * 1024;
/// Unfinished uploads one account may have at once.
pub const MAX_ACTIVE: i64 = 10;
/// Unfinished uploads are dropped after this long.
pub const EXPIRY_HOURS: i64 = 24;
/// Raw `Upload-Metadata` header size.
const MAX_METADATA_BYTES: usize = 4096;
const MAX_METADATA_PAIRS: usize = 16;

fn bad(reason: &str) -> CoreError {
    CoreError::InvalidValue {
        field: "upload".into(),
        reason: reason.into(),
    }
}

/// `Tus-Resumable` must name the version this server speaks.
pub fn check_version(header: Option<&str>) -> CoreResult<()> {
    match header.map(str::trim) {
        Some(TUS_VERSION) => Ok(()),
        _ => Err(bad("Tus-Resumable must be 1.0.0")),
    }
}

/// A non-negative decimal header value (`Upload-Length`, `Upload-Offset`).
pub fn parse_size(header: Option<&str>, name: &str) -> CoreResult<u64> {
    let v = header.map(str::trim).unwrap_or_default();
    if v.is_empty() || v.len() > 19 || !v.bytes().all(|b| b.is_ascii_digit()) {
        return Err(bad(&format!("{name} must be a whole number")));
    }
    v.parse()
        .map_err(|_| bad(&format!("{name} must be a whole number")))
}

/// `Upload-Metadata`: comma-separated `key base64value` pairs. Keys are
/// ASCII without spaces or commas and appear once; values must be UTF-8.
pub fn parse_metadata(header: Option<&str>) -> CoreResult<BTreeMap<String, String>> {
    let mut out = BTreeMap::new();
    let Some(raw) = header.map(str::trim).filter(|h| !h.is_empty()) else {
        return Ok(out);
    };
    if raw.len() > MAX_METADATA_BYTES {
        return Err(bad("Upload-Metadata is too long"));
    }
    for pair in raw.split(',') {
        let mut parts = pair.trim().splitn(2, ' ');
        let key = parts.next().unwrap_or_default();
        let value = parts.next().unwrap_or_default().trim();
        if key.is_empty() || !key.bytes().all(|b| b.is_ascii_graphic() && b != b',') {
            return Err(bad("invalid Upload-Metadata key"));
        }
        let decoded = base64::engine::general_purpose::STANDARD
            .decode(value)
            .map_err(|_| bad("Upload-Metadata values must be base64"))?;
        let text =
            String::from_utf8(decoded).map_err(|_| bad("Upload-Metadata values must be text"))?;
        if out.insert(key.to_owned(), text).is_some() {
            return Err(bad("repeated Upload-Metadata key"));
        }
        if out.len() > MAX_METADATA_PAIRS {
            return Err(bad("too many Upload-Metadata entries"));
        }
    }
    Ok(out)
}

/// Why a chunk cannot be appended.
#[derive(Debug, PartialEq, Eq)]
pub enum ChunkError {
    /// The client's offset is not the server's (409).
    Mismatch,
    /// The chunk would go past `Upload-Length` (413).
    PastEnd,
}

/// Where a chunk of `chunk` bytes sent at `offset` leaves an upload of
/// `length` bytes that has `received` so far.
pub fn next_offset(length: u64, received: u64, offset: u64, chunk: u64) -> Result<u64, ChunkError> {
    if offset != received {
        return Err(ChunkError::Mismatch);
    }
    match offset.checked_add(chunk) {
        Some(end) if end <= length => Ok(end),
        _ => Err(ChunkError::PastEnd),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn version_is_exact() {
        assert!(check_version(Some("1.0.0")).is_ok());
        assert!(check_version(Some("0.2.2")).is_err());
        assert!(check_version(None).is_err());
    }

    #[test]
    fn sizes_are_plain_digits() {
        assert_eq!(parse_size(Some(" 42 "), "Upload-Length").unwrap(), 42);
        assert_eq!(parse_size(Some("0"), "Upload-Offset").unwrap(), 0);
        for bad in ["", "-1", "+1", "1e3", "0x10", "1.5", "99999999999999999999"] {
            assert!(parse_size(Some(bad), "x").is_err(), "{bad}");
        }
        assert!(parse_size(None, "x").is_err());
    }

    #[test]
    fn metadata_pairs() {
        let m = parse_metadata(Some("filename d29ybGQucG5n,folder cHVi, empty")).unwrap();
        assert_eq!(m["filename"], "world.png");
        assert_eq!(m["folder"], "pub");
        assert_eq!(m["empty"], "");
        assert!(parse_metadata(None).unwrap().is_empty());
        assert!(parse_metadata(Some("a !!!")).is_err());
        assert!(parse_metadata(Some("a YQ==,a Yg==")).is_err());
        assert!(parse_metadata(Some("a YQ==,,b YQ==")).is_err());
        assert!(parse_metadata(Some("a /w==")).is_err());
        assert!(parse_metadata(Some(&"a YQ==,".repeat(2000))).is_err());
        let many: Vec<String> = (0..20).map(|i| format!("k{i} YQ==")).collect();
        assert!(parse_metadata(Some(&many.join(","))).is_err());
    }

    #[test]
    fn offsets() {
        assert_eq!(next_offset(10, 0, 0, 4).unwrap(), 4);
        assert_eq!(next_offset(10, 4, 4, 6).unwrap(), 10);
        assert_eq!(next_offset(10, 4, 4, 0).unwrap(), 4);
        assert_eq!(next_offset(10, 4, 0, 4), Err(ChunkError::Mismatch));
        assert_eq!(next_offset(10, 4, 4, 7), Err(ChunkError::PastEnd));
        assert_eq!(
            next_offset(u64::MAX, 1, 1, u64::MAX),
            Err(ChunkError::PastEnd)
        );
    }
}
