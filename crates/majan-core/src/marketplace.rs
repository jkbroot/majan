//! Plugin marketplace: a remote index of plugins, signed with Ed25519, whose
//! artifacts are pinned by size and sha256.
//!
//! This module holds the pure rules: parsing and checking the index against
//! its limits, comparing versions, checking a fetched artifact against its
//! index entry, downgrade detection, and decoding the configured key and the
//! detached signature. Fetching, the signature check itself and installing
//! live in the server (`services/marketplace.rs`).

use std::cmp::Ordering;
use std::collections::{BTreeMap, HashSet};

use base64::Engine as _;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use url::Url;

use crate::ident::Ident;
use crate::plugin::{Plugin, valid_version};

/// Index format this server reads.
pub const FORMAT: u32 = 1;
/// Largest index file.
pub const MAX_INDEX_BYTES: usize = 2 * 1024 * 1024;
/// Largest artifact (one plugin manifest).
pub const MAX_ARTIFACT_BYTES: u64 = 8 * 1024 * 1024;
/// Largest detached signature file (base64 of 64 bytes, with room for whitespace).
pub const MAX_SIGNATURE_BYTES: usize = 1024;
pub const MAX_PLUGINS: usize = 500;
pub const MAX_VERSIONS: usize = 50;
pub const MAX_LOCALES: usize = 20;
pub const MAX_NAME_CHARS: usize = 80;
pub const MAX_DESCRIPTION_CHARS: usize = 500;
pub const MAX_AUTHOR_CHARS: usize = 80;
pub const MAX_LICENSE_CHARS: usize = 80;
pub const MAX_TAGS: usize = 10;
pub const MAX_TAG_CHARS: usize = 30;
const MAX_LOCALE_KEY: usize = 10;
const MAX_INDEX_NAME_CHARS: usize = 120;
const MAX_URL_CHARS: usize = 2048;
const MAX_TIME_CHARS: usize = 40;

/// The index file. Unknown keys are ignored.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Index {
    pub format: u32,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub updated_at: Option<String>,
    #[serde(default)]
    pub plugins: Vec<Entry>,
}

/// One plugin of the index.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Entry {
    pub id: String,
    #[serde(default)]
    pub name: BTreeMap<String, String>,
    #[serde(default)]
    pub description: BTreeMap<String, String>,
    #[serde(default)]
    pub author: Option<String>,
    #[serde(default)]
    pub homepage: Option<String>,
    #[serde(default)]
    pub license: Option<String>,
    #[serde(default)]
    pub tags: Vec<String>,
    pub versions: Vec<Release>,
}

/// One published version of a plugin.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Release {
    pub version: String,
    pub url: String,
    pub sha256: String,
    pub size: u64,
    #[serde(default)]
    pub published_at: Option<String>,
}

/// `major.minor.patch` as numbers.
pub type Semver = (u64, u64, u64);

/// Parses `major.minor.patch` (the plugin version rule).
pub fn semver(v: &str) -> Option<Semver> {
    if !valid_version(v) {
        return None;
    }
    let mut it = v.split('.').map(|p| p.parse::<u64>().ok());
    Some((it.next()??, it.next()??, it.next()??))
}

/// Orders two versions numerically. Invalid versions sort first.
pub fn compare(a: &str, b: &str) -> Ordering {
    semver(a).cmp(&semver(b))
}

/// True when installing `target` over `installed` goes back in version.
/// The same version again is a reinstall, not a downgrade.
pub fn is_downgrade(installed: &str, target: &str) -> bool {
    compare(target, installed) == Ordering::Less
}

impl Entry {
    /// The highest version (every entry of a checked index has one).
    pub fn latest(&self) -> Option<&Release> {
        self.versions
            .iter()
            .max_by(|a, b| compare(&a.version, &b.version))
    }

    /// The release with exactly this version.
    pub fn release(&self, version: &str) -> Option<&Release> {
        self.versions.iter().find(|r| r.version == version)
    }
}

impl Index {
    pub fn entry(&self, id: &str) -> Option<&Entry> {
        self.plugins.iter().find(|p| p.id == id)
    }
}

fn chars(s: &str) -> usize {
    s.chars().count()
}

fn locale_map(what: &str, m: &BTreeMap<String, String>, max: usize) -> Result<(), String> {
    if m.len() > MAX_LOCALES {
        return Err(format!("{what} has more than {MAX_LOCALES} locales"));
    }
    for (k, v) in m {
        if k.is_empty()
            || k.len() > MAX_LOCALE_KEY
            || !k.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
        {
            return Err(format!("{what} has an invalid locale `{k}`"));
        }
        if chars(v) > max {
            return Err(format!("{what} ({k}) is longer than {max} characters"));
        }
    }
    Ok(())
}

fn short(what: &str, v: &Option<String>, max: usize) -> Result<(), String> {
    match v {
        Some(s) if chars(s) > max => Err(format!("{what} is longer than {max} characters")),
        _ => Ok(()),
    }
}

/// True for an absolute http(s) URL with a host and no credentials.
/// `http` passes only when `allow_http` is set.
pub fn url_ok(raw: &str, allow_http: bool) -> bool {
    if raw.len() > MAX_URL_CHARS {
        return false;
    }
    let Ok(u) = Url::parse(raw) else { return false };
    let scheme_ok = u.scheme() == "https" || (allow_http && u.scheme() == "http");
    scheme_ok
        && u.host_str().is_some_and(|h| !h.is_empty())
        && u.username().is_empty()
        && u.password().is_none()
}

/// 64 lowercase hex digits.
pub fn sha_ok(s: &str) -> bool {
    s.len() == 64
        && s.bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

fn time_ok(v: &Option<String>) -> bool {
    v.as_ref().is_none_or(|s| s.len() <= MAX_TIME_CHARS)
}

/// Parses and checks an index file. `allow_http` lets artifact URLs use http
/// (local tests only, with `MAJAN_MARKETPLACE_ALLOW_PRIVATE`).
pub fn parse_index(bytes: &[u8], allow_http: bool) -> Result<Index, String> {
    if bytes.len() > MAX_INDEX_BYTES {
        return Err(format!("the index is larger than {MAX_INDEX_BYTES} bytes"));
    }
    let index: Index =
        serde_json::from_slice(bytes).map_err(|e| format!("the index is not valid: {e}"))?;
    check_index(&index, allow_http)?;
    Ok(index)
}

/// Checks every limit of an index.
pub fn check_index(index: &Index, allow_http: bool) -> Result<(), String> {
    if index.format != FORMAT {
        return Err(format!(
            "index format {} is not supported (this server reads format {FORMAT})",
            index.format
        ));
    }
    if chars(&index.name) > MAX_INDEX_NAME_CHARS {
        return Err(format!(
            "the index name is longer than {MAX_INDEX_NAME_CHARS} characters"
        ));
    }
    if !time_ok(&index.updated_at) {
        return Err("`updated_at` is too long".into());
    }
    if index.plugins.len() > MAX_PLUGINS {
        return Err(format!("the index lists more than {MAX_PLUGINS} plugins"));
    }
    let mut ids = HashSet::new();
    for p in &index.plugins {
        check_entry(p, allow_http)?;
        if !ids.insert(p.id.as_str()) {
            return Err(format!("plugin `{}` is listed twice", p.id));
        }
    }
    Ok(())
}

fn check_entry(p: &Entry, allow_http: bool) -> Result<(), String> {
    Ident::parse_user(&p.id).map_err(|e| format!("plugin id `{}`: {e}", p.id))?;
    let at = |m: String| format!("plugin `{}`: {m}", p.id);
    locale_map("name", &p.name, MAX_NAME_CHARS).map_err(at)?;
    locale_map("description", &p.description, MAX_DESCRIPTION_CHARS).map_err(at)?;
    short("author", &p.author, MAX_AUTHOR_CHARS).map_err(at)?;
    short("license", &p.license, MAX_LICENSE_CHARS).map_err(at)?;
    if let Some(h) = &p.homepage
        && !url_ok(h, false)
    {
        return Err(at("homepage must be an https URL".into()));
    }
    if p.tags.len() > MAX_TAGS {
        return Err(at(format!("more than {MAX_TAGS} tags")));
    }
    for t in &p.tags {
        if t.is_empty()
            || t.len() > MAX_TAG_CHARS
            || !t
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
        {
            return Err(at(format!(
                "tag `{t}` must be 1-{MAX_TAG_CHARS} characters of a-z, 0-9 and -"
            )));
        }
    }
    if p.versions.is_empty() {
        return Err(at("no versions".into()));
    }
    if p.versions.len() > MAX_VERSIONS {
        return Err(at(format!("more than {MAX_VERSIONS} versions")));
    }
    let mut seen = HashSet::new();
    for r in &p.versions {
        let Some(v) = semver(&r.version) else {
            return Err(at(format!("version `{}` must look like 1.2.3", r.version)));
        };
        if !seen.insert(v) {
            return Err(at(format!("version `{}` is listed twice", r.version)));
        }
        if !url_ok(&r.url, allow_http) {
            return Err(at(format!("version {}: url must be https", r.version)));
        }
        if !sha_ok(&r.sha256) {
            return Err(at(format!(
                "version {}: sha256 must be 64 lowercase hex digits",
                r.version
            )));
        }
        if r.size == 0 || r.size > MAX_ARTIFACT_BYTES {
            return Err(at(format!(
                "version {}: size must be 1 to {MAX_ARTIFACT_BYTES} bytes",
                r.version
            )));
        }
        if !time_ok(&r.published_at) {
            return Err(at(format!(
                "version {}: published_at is too long",
                r.version
            )));
        }
    }
    Ok(())
}

/// The configured index URL: https (http only with `allow_http`), with a
/// host, and no credentials, query or fragment (its signature lives at
/// `<url>.sig`, which a query or fragment would break).
pub fn index_url_ok(raw: &str, allow_http: bool) -> bool {
    url_ok(raw, allow_http)
        && Url::parse(raw).is_ok_and(|u| u.query().is_none() && u.fragment().is_none())
        && !raw.contains('?')
        && !raw.contains('#')
}

/// Rollback guard: a verified index must not be older than the newest one
/// accepted before (`updated_at` in milliseconds since the epoch). An equal
/// time is fine. Once an index carried a time, one without a time is refused.
pub fn check_fresh(accepted: Option<i64>, got: Option<i64>) -> Result<(), String> {
    match (accepted, got) {
        (Some(a), Some(g)) if g < a => Err("the index is older than one already accepted".into()),
        (Some(_), None) => Err("the index has no `updated_at`, but an earlier one had".into()),
        _ => Ok(()),
    }
}

/// Lowercase hex sha256.
pub fn sha256_hex(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let digest = Sha256::digest(bytes);
    let mut out = String::with_capacity(64);
    for b in digest {
        out.push(HEX[(b >> 4) as usize] as char);
        out.push(HEX[(b & 0x0f) as usize] as char);
    }
    out
}

/// The byte cap of an artifact fetch: its declared size, at most 8 MiB.
pub fn artifact_cap(r: &Release) -> u64 {
    r.size.min(MAX_ARTIFACT_BYTES)
}

/// Checks fetched artifact bytes against their entry and returns the plugin:
/// exact size, sha256, a plugin manifest with the same id and version that
/// passes full plugin validation.
pub fn check_artifact(id: &str, r: &Release, bytes: &[u8]) -> Result<Plugin, String> {
    if bytes.len() as u64 != r.size {
        return Err(format!(
            "the artifact is {} bytes; the index says {}",
            bytes.len(),
            r.size
        ));
    }
    let sum = sha256_hex(bytes);
    if sum != r.sha256 {
        return Err("the artifact sha256 does not match the index".into());
    }
    let plugin: Plugin = serde_json::from_slice(bytes)
        .map_err(|e| format!("the artifact is not a plugin manifest: {e}"))?;
    check_identity(id, r, &plugin)?;
    plugin
        .validate()
        .map_err(|e| format!("the plugin is not valid: {e}"))?;
    Ok(plugin)
}

/// The manifest's id and version must be the entry's.
pub fn check_identity(id: &str, r: &Release, plugin: &Plugin) -> Result<(), String> {
    if plugin.id != id {
        return Err(format!("the manifest id `{}` is not `{id}`", plugin.id));
    }
    if plugin.version != r.version {
        return Err(format!(
            "the manifest version `{}` is not `{}`",
            plugin.version, r.version
        ));
    }
    Ok(())
}

fn b64(raw: &str) -> Option<Vec<u8>> {
    base64::engine::general_purpose::STANDARD
        .decode(raw.trim())
        .ok()
}

/// The configured public key: standard base64 of the raw 32-byte Ed25519 key.
pub fn decode_key(raw: &str) -> Result<[u8; 32], String> {
    b64(raw)
        .and_then(|v| v.try_into().ok())
        .ok_or_else(|| "the marketplace key must be base64 of 32 bytes".into())
}

/// The detached signature file: standard base64 of the raw 64-byte signature,
/// surrounding whitespace trimmed.
pub fn decode_signature(raw: &[u8]) -> Result<[u8; 64], String> {
    if raw.len() > MAX_SIGNATURE_BYTES {
        return Err("the signature file is too large".into());
    }
    std::str::from_utf8(raw)
        .ok()
        .and_then(b64)
        .and_then(|v| v.try_into().ok())
        .ok_or_else(|| "the signature must be base64 of 64 bytes".into())
}

/// Where the signature of an index lives.
pub fn signature_url(index_url: &str) -> String {
    format!("{index_url}.sig")
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Value, json};

    fn manifest(id: &str, version: &str) -> Value {
        json!({"format": 1, "id": id, "version": version, "name": {"en": "Demo"},
               "operations": {"double": {"input": {"n": {"type": "integer"}}, "source": "return input.n * 2;"}}})
    }

    fn release(version: &str, bytes: &[u8]) -> Release {
        Release {
            version: version.into(),
            url: format!("https://cdn.example/demo-{version}.json"),
            sha256: sha256_hex(bytes),
            size: bytes.len() as u64,
            published_at: Some("2026-12-07T10:00:00Z".into()),
        }
    }

    fn index_json() -> Value {
        json!({
            "format": 1, "name": "Majan community", "updated_at": "2026-12-07T10:00:00Z", "extra": true,
            "plugins": [{
                "id": "panel_demo", "name": {"ar": "عرض", "en": "Demo"}, "description": {"en": "A demo"},
                "author": "Example", "homepage": "https://example.com", "license": "MIT", "tags": ["content", "ui-2"],
                "unknown": {"x": 1},
                "versions": [
                    {"version": "1.2.0", "url": "https://example.com/a.json", "sha256": "a".repeat(64), "size": 10},
                    {"version": "1.10.0", "url": "https://example.com/b.json", "sha256": "b".repeat(64), "size": 10},
                    {"version": "1.9.3", "url": "https://example.com/c.json", "sha256": "c".repeat(64), "size": 10}
                ]
            }]
        })
    }

    fn parse(v: &Value) -> Result<Index, String> {
        parse_index(&serde_json::to_vec(v).unwrap(), false)
    }

    fn broken(edit: impl FnOnce(&mut Value)) -> String {
        let mut v = index_json();
        edit(&mut v);
        parse(&v).expect_err("should be refused")
    }

    #[test]
    fn parses_a_good_index_and_ignores_unknown_keys() {
        let i = parse(&index_json()).unwrap();
        assert_eq!(i.name, "Majan community");
        assert_eq!(i.plugins.len(), 1);
        assert_eq!(
            i.entry("panel_demo").unwrap().latest().unwrap().version,
            "1.10.0"
        );
        assert!(i.entry("nope").is_none());
        assert_eq!(
            i.plugins[0].release("1.9.3").unwrap().sha256,
            "c".repeat(64)
        );
        // Optional fields may be missing.
        let min = json!({"format": 1, "plugins": [{"id": "x", "versions": [
            {"version": "0.0.1", "url": "https://e.com/x", "sha256": "0".repeat(64), "size": 1}]}]});
        let i = parse(&min).unwrap();
        assert!(i.plugins[0].tags.is_empty() && i.plugins[0].homepage.is_none());
    }

    #[test]
    fn refuses_bad_top_level() {
        assert!(parse_index(b"not json", false).is_err());
        assert!(
            parse_index(&vec![b' '; MAX_INDEX_BYTES + 1], false)
                .unwrap_err()
                .contains("larger")
        );
        assert!(broken(|v| v["format"] = json!(2)).contains("format"));
        assert!(broken(|v| v["name"] = json!("n".repeat(121))).contains("name"));
        assert!(broken(|v| v["updated_at"] = json!("t".repeat(41))).contains("updated_at"));
        let many: Vec<Value> = (0..=MAX_PLUGINS)
            .map(|n| json!({"id": format!("p{n}"), "versions": [
                {"version": "1.0.0", "url": "https://e.com/x", "sha256": "0".repeat(64), "size": 1}]}))
            .collect();
        assert!(broken(|v| v["plugins"] = json!(many)).contains("more than"));
    }

    #[test]
    fn refuses_bad_entries() {
        assert!(broken(|v| v["plugins"][0]["id"] = json!("Bad-Id")).contains("id"));
        assert!(broken(|v| v["plugins"][0]["id"] = json!("majan_x")).contains("id"));
        assert!(
            broken(|v| {
                let p = v["plugins"][0].clone();
                v["plugins"].as_array_mut().unwrap().push(p);
            })
            .contains("twice")
        );
        assert!(broken(|v| v["plugins"][0]["name"]["en"] = json!("n".repeat(81))).contains("80"));
        assert!(
            broken(|v| v["plugins"][0]["description"]["en"] = json!("d".repeat(501)))
                .contains("500")
        );
        // 80 Arabic characters are fine (characters, not bytes).
        let mut ok = index_json();
        ok["plugins"][0]["name"]["ar"] = json!("ع".repeat(80));
        assert!(parse(&ok).is_ok());
        let locales: serde_json::Map<String, Value> =
            (0..21).map(|n| (format!("l{n}"), json!("x"))).collect();
        assert!(broken(|v| v["plugins"][0]["name"] = Value::Object(locales)).contains("locales"));
        assert!(broken(|v| v["plugins"][0]["name"] = json!({"<b>": "x"})).contains("locale"));
        assert!(broken(|v| v["plugins"][0]["author"] = json!("a".repeat(81))).contains("author"));
        assert!(broken(|v| v["plugins"][0]["license"] = json!("l".repeat(81))).contains("license"));
        assert!(
            broken(|v| v["plugins"][0]["homepage"] = json!("http://example.com"))
                .contains("homepage")
        );
        assert!(
            broken(|v| v["plugins"][0]["homepage"] = json!("javascript:alert(1)"))
                .contains("homepage")
        );
        let tags: Vec<String> = (0..11).map(|n| format!("t{n}")).collect();
        assert!(broken(|v| v["plugins"][0]["tags"] = json!(tags)).contains("tags"));
        assert!(broken(|v| v["plugins"][0]["tags"] = json!(["Upper"])).contains("tag"));
        assert!(broken(|v| v["plugins"][0]["tags"] = json!(["t".repeat(31)])).contains("tag"));
        assert!(broken(|v| v["plugins"][0]["tags"] = json!([""])).contains("tag"));
    }

    #[test]
    fn refuses_bad_versions() {
        assert!(broken(|v| v["plugins"][0]["versions"] = json!([])).contains("no versions"));
        let many: Vec<Value> = (0..=MAX_VERSIONS)
            .map(|n| json!({"version": format!("1.0.{n}"), "url": "https://e.com/x", "sha256": "0".repeat(64), "size": 1}))
            .collect();
        assert!(broken(|v| v["plugins"][0]["versions"] = json!(many)).contains("versions"));
        assert!(
            broken(|v| v["plugins"][0]["versions"][0]["version"] = json!("1.2")).contains("1.2.3")
        );
        assert!(
            broken(|v| v["plugins"][0]["versions"][0]["version"] = json!("1.2.0-beta"))
                .contains("1.2.3")
        );
        // 1.10.0 and 01.10.0 are the same version.
        assert!(
            broken(|v| v["plugins"][0]["versions"][0]["version"] = json!("01.10.0"))
                .contains("twice")
        );
        assert!(
            broken(|v| v["plugins"][0]["versions"][0]["url"] = json!("http://e.com/a"))
                .contains("https")
        );
        assert!(
            broken(|v| v["plugins"][0]["versions"][0]["url"] = json!("https://u:p@e.com/a"))
                .contains("https")
        );
        assert!(
            broken(|v| v["plugins"][0]["versions"][0]["url"] = json!("file:///etc/passwd"))
                .contains("https")
        );
        assert!(
            broken(|v| v["plugins"][0]["versions"][0]["sha256"] = json!("A".repeat(64)))
                .contains("sha256")
        );
        assert!(
            broken(|v| v["plugins"][0]["versions"][0]["sha256"] = json!("a".repeat(63)))
                .contains("sha256")
        );
        assert!(broken(|v| v["plugins"][0]["versions"][0]["size"] = json!(0)).contains("size"));
        assert!(
            broken(|v| v["plugins"][0]["versions"][0]["size"] = json!(MAX_ARTIFACT_BYTES + 1))
                .contains("size")
        );
        assert!(broken(|v| v["plugins"][0]["versions"][0]["size"] = json!(-1)).contains("valid"));
        assert!(
            broken(|v| v["plugins"][0]["versions"][0]
                .as_object_mut()
                .unwrap()
                .remove("sha256")
                .map(|_| ())
                .unwrap())
            .contains("valid")
        );
    }

    #[test]
    fn http_urls_only_when_allowed() {
        let mut v = index_json();
        v["plugins"][0]["versions"][0]["url"] = json!("http://172.17.0.1:9000/a.json");
        let bytes = serde_json::to_vec(&v).unwrap();
        assert!(parse_index(&bytes, false).is_err());
        assert!(parse_index(&bytes, true).is_ok());
        // The homepage stays https-only.
        v["plugins"][0]["homepage"] = json!("http://example.com");
        assert!(parse_index(&serde_json::to_vec(&v).unwrap(), true).is_err());
    }

    #[test]
    fn compares_versions_numerically() {
        assert_eq!(compare("1.10.0", "1.9.9"), Ordering::Greater);
        assert_eq!(compare("2.0.0", "10.0.0"), Ordering::Less);
        assert_eq!(compare("1.0.0", "1.0.0"), Ordering::Equal);
        assert_eq!(compare("01.0.0", "1.0.0"), Ordering::Equal);
        assert_eq!(compare("bad", "0.0.0"), Ordering::Less);
        assert_eq!(semver("1.2.3"), Some((1, 2, 3)));
        assert_eq!(semver("1.2"), None);
        assert_eq!(semver("1.2.x"), None);
    }

    #[test]
    fn detects_downgrades() {
        assert!(is_downgrade("1.2.0", "1.1.9"));
        assert!(is_downgrade("1.10.0", "1.9.0"));
        assert!(!is_downgrade("1.2.0", "1.2.0"));
        assert!(!is_downgrade("1.2.0", "1.3.0"));
        assert!(!is_downgrade("1.9.0", "1.10.0"));
    }

    #[test]
    fn accepts_a_matching_artifact() {
        let bytes = serde_json::to_vec(&manifest("demo", "1.0.0")).unwrap();
        let r = release("1.0.0", &bytes);
        let p = check_artifact("demo", &r, &bytes).unwrap();
        assert_eq!((p.id.as_str(), p.version.as_str()), ("demo", "1.0.0"));
    }

    #[test]
    fn refuses_mismatched_artifacts() {
        let bytes = serde_json::to_vec(&manifest("demo", "1.0.0")).unwrap();
        let r = release("1.0.0", &bytes);
        // Size.
        let mut longer = bytes.clone();
        longer.push(b' ');
        assert!(
            check_artifact("demo", &r, &longer)
                .unwrap_err()
                .contains("bytes")
        );
        // Same size, other content.
        let mut tampered = bytes.clone();
        let at = tampered.iter().position(|b| *b == b'2').unwrap();
        tampered[at] = b'3';
        assert!(
            check_artifact("demo", &r, &tampered)
                .unwrap_err()
                .contains("sha256")
        );
        // Id and version.
        let other = serde_json::to_vec(&manifest("other", "1.0.0")).unwrap();
        assert!(
            check_artifact("demo", &release("1.0.0", &other), &other)
                .unwrap_err()
                .contains("id")
        );
        let newer = serde_json::to_vec(&manifest("demo", "1.0.1")).unwrap();
        assert!(
            check_artifact("demo", &release("1.0.0", &newer), &newer)
                .unwrap_err()
                .contains("version")
        );
        // Not a manifest, and a manifest that fails plugin validation.
        let junk = b"[1,2,3]".to_vec();
        assert!(
            check_artifact("demo", &release("1.0.0", &junk), &junk)
                .unwrap_err()
                .contains("manifest")
        );
        let mut empty = manifest("demo", "1.0.0");
        empty["operations"] = json!({});
        let empty = serde_json::to_vec(&empty).unwrap();
        assert!(
            check_artifact("demo", &release("1.0.0", &empty), &empty)
                .unwrap_err()
                .contains("not valid")
        );
    }

    #[test]
    fn artifact_cap_is_the_smaller_of_size_and_limit() {
        let r = release("1.0.0", b"abc");
        assert_eq!(artifact_cap(&r), 3);
        let big = Release {
            size: u64::MAX,
            ..r
        };
        assert_eq!(artifact_cap(&big), MAX_ARTIFACT_BYTES);
    }

    #[test]
    fn sha256_hex_matches_a_known_digest() {
        assert_eq!(
            sha256_hex(b"abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }

    #[test]
    fn decodes_keys_and_signatures() {
        let key = base64::engine::general_purpose::STANDARD.encode([7u8; 32]);
        assert_eq!(decode_key(&key).unwrap(), [7u8; 32]);
        assert_eq!(decode_key(&format!("  {key}\n")).unwrap(), [7u8; 32]);
        assert!(decode_key(&base64::engine::general_purpose::STANDARD.encode([7u8; 31])).is_err());
        assert!(decode_key("not base64!").is_err());
        // URL-safe or unpadded forms are not the configured form.
        let urlsafe = base64::engine::general_purpose::URL_SAFE_NO_PAD.encode([0xfbu8; 32]);
        assert!(decode_key(&urlsafe).is_err());

        let sig = base64::engine::general_purpose::STANDARD.encode([9u8; 64]);
        assert_eq!(
            decode_signature(format!("{sig}\n").as_bytes()).unwrap(),
            [9u8; 64]
        );
        assert!(
            decode_signature(
                base64::engine::general_purpose::STANDARD
                    .encode([9u8; 63])
                    .as_bytes()
            )
            .is_err()
        );
        assert!(decode_signature(&[0xff, 0xfe]).is_err());
        assert!(decode_signature(&vec![b'A'; MAX_SIGNATURE_BYTES + 1]).is_err());
        assert_eq!(
            signature_url("https://e.com/index.json"),
            "https://e.com/index.json.sig"
        );
    }

    #[test]
    fn index_url_rule() {
        assert!(index_url_ok("https://e.com/index.json", false));
        assert!(index_url_ok("http://mkt:9000/index.json", true));
        assert!(!index_url_ok("http://e.com/index.json", false));
        assert!(!index_url_ok("https://e.com/index.json?v=1", false));
        assert!(!index_url_ok("https://e.com/index.json?", false));
        assert!(!index_url_ok("https://e.com/index.json#x", false));
        assert!(!index_url_ok("https://u:p@e.com/index.json", false));
        assert!(!index_url_ok("https://u@e.com/index.json", false));
    }

    #[test]
    fn freshness() {
        assert!(check_fresh(None, None).is_ok());
        assert!(check_fresh(None, Some(5)).is_ok());
        assert!(check_fresh(Some(5), Some(5)).is_ok());
        assert!(check_fresh(Some(5), Some(6)).is_ok());
        assert!(check_fresh(Some(5), Some(4)).is_err());
        assert!(check_fresh(Some(5), None).is_err());
    }

    #[test]
    fn url_rule() {
        assert!(url_ok("https://e.com/a.json", false));
        assert!(!url_ok("http://e.com/a.json", false));
        assert!(url_ok("http://e.com/a.json", true));
        assert!(!url_ok("ftp://e.com/a.json", true));
        assert!(!url_ok("https://", false));
        assert!(!url_ok(
            &format!("https://e.com/{}", "a".repeat(MAX_URL_CHARS)),
            false
        ));
    }
}
