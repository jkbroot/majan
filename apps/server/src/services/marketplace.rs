//! Use-case: the plugin marketplace (rules in `majan_core::marketplace`).
//!
//! - Configuration comes from the env only: `MAJAN_MARKETPLACE_INDEX`,
//!   `MAJAN_MARKETPLACE_KEY`, `MAJAN_MARKETPLACE_UNSIGNED`,
//!   `MAJAN_MARKETPLACE_ALLOW_PRIVATE`.
//! - The index and its detached `.sig` are fetched through the guarded fetch
//!   (`services::fetch`); the Ed25519 signature is checked over the exact
//!   bytes before anything is parsed. A missing key fails closed unless the
//!   install runs unsigned on purpose.
//! - A verified index is kept 5 minutes; a failed fetch drops it. Verified
//!   artifacts are kept 10 minutes by sha256, 64 MiB in all.
//! - Rollback guard: the newest accepted `updated_at` per index URL is stored
//!   (`majan_settings`, key `marketplace_index`); an older index is refused.
//! - Installs go through `plugins::save_from`, the same path as
//!   `PUT /admin/plugins/{id}`, with the origin and the audit row written in
//!   the save's transaction. Refused in branch mode.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use base64::Engine as _;
use jsonwebtoken::{Algorithm, DecodingKey};
use majan_core::marketplace::{self as rules, Index, Release};
use majan_core::plugin::Plugin;
use majan_core::ports::AuditEntry;
use serde_json::{Value, json};

use super::engine::Engine;
use super::fetch::{self, Guard};
use super::plugins::{self, Refused};

const INDEX_TTL: Duration = Duration::from_secs(5 * 60);
const ARTIFACT_TTL: Duration = Duration::from_secs(10 * 60);
const FETCH_TIMEOUT: Duration = Duration::from_secs(10);
/// Total artifact bytes kept in memory.
const MAX_CACHED_BYTES: u64 = 64 * 1024 * 1024;
/// `majan_settings` key of the rollback guard.
const FRESHNESS_KEY: &str = "marketplace_index";

/// A refusal with a stable `code` the panel keys on.
#[derive(Debug, Clone)]
pub struct Failure {
    pub status: u16,
    pub code: &'static str,
    pub message: String,
}

impl Failure {
    fn new(status: u16, code: &'static str, message: impl Into<String>) -> Self {
        Self {
            status,
            code,
            message: message.into(),
        }
    }

    /// 422 `invalid`: a malformed request.
    pub fn invalid(message: impl Into<String>) -> Self {
        Self::new(422, "invalid", message)
    }

    pub fn body(&self) -> Value {
        json!({ "message": self.message, "code": self.code })
    }
}

/// A failure, or an ordinary error (storage, or the plugin save's own refusals).
#[derive(Debug)]
pub enum Error {
    Coded(Failure),
    Other(laravel::Error),
}

impl From<Failure> for Error {
    fn from(f: Failure) -> Self {
        Error::Coded(f)
    }
}

impl From<laravel::Error> for Error {
    fn from(e: laravel::Error) -> Self {
        Error::Other(e)
    }
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Error::Coded(c) => write!(f, "{} ({})", c.message, c.code),
            Error::Other(e) => write!(f, "{e}"),
        }
    }
}

pub type Result<T> = std::result::Result<T, Error>;

/// The marketplace settings, read from the env.
#[derive(Debug, Clone, PartialEq)]
pub struct Config {
    pub index: String,
    /// The raw configured key, decoded when it is used (a bad key fails closed).
    pub key: Option<String>,
    pub unsigned: bool,
    pub allow_private: bool,
}

fn flag(name: &str) -> bool {
    std::env::var(name).is_ok_and(|v| v.trim() == "true")
}

/// `None` when `MAJAN_MARKETPLACE_INDEX` is unset or empty: the marketplace is off.
pub fn config() -> Option<Config> {
    let index = std::env::var("MAJAN_MARKETPLACE_INDEX").ok()?.trim().to_owned();
    if index.is_empty() {
        return None;
    }
    let allow_private = flag("MAJAN_MARKETPLACE_ALLOW_PRIVATE");
    if !rules::index_url_ok(&index, allow_private) {
        static WARNED: std::sync::Once = std::sync::Once::new();
        WARNED.call_once(|| {
            tracing::warn!(
                "MAJAN_MARKETPLACE_INDEX must be an https URL without credentials, query or fragment; the marketplace is off"
            )
        });
        return None;
    }
    Some(Config {
        index,
        key: std::env::var("MAJAN_MARKETPLACE_KEY")
            .ok()
            .map(|k| k.trim().to_owned())
            .filter(|k| !k.is_empty()),
        unsigned: flag("MAJAN_MARKETPLACE_UNSIGNED"),
        allow_private,
    })
}

fn require_config() -> Result<Config> {
    config().ok_or_else(|| Failure::new(404, "disabled", "the marketplace is off").into())
}

/// Whether the index must be signed. A key that is set is always used.
fn signed(c: &Config) -> bool {
    c.key.is_some() || !c.unsigned
}

fn guard(c: &Config, max_bytes: u64) -> Guard {
    Guard {
        allow_private: c.allow_private,
        timeout: FETCH_TIMEOUT,
        max_bytes,
        accept: "application/json",
    }
}

/// Checks an Ed25519 signature (same primitive as passkeys).
pub fn verify(key: &[u8; 32], message: &[u8], signature: &[u8; 64]) -> bool {
    let b64 = |b: &[u8]| base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(b);
    let Ok(key) = DecodingKey::from_ed_components(&b64(key)) else {
        return false;
    };
    jsonwebtoken::crypto::verify(&b64(signature), message, &key, Algorithm::EdDSA).unwrap_or(false)
}

/// A verified index.
#[derive(Debug)]
pub struct Loaded {
    pub index: Index,
    pub signed: bool,
}

type IndexCache = Option<(String, Instant, Arc<Loaded>)>;

static INDEX: Mutex<IndexCache> = Mutex::new(None);

struct CachedArtifact {
    at: Instant,
    plugin: Plugin,
    /// The artifact's byte length, counted against the cache cap.
    size: u64,
}

static ARTIFACTS: Mutex<Option<HashMap<String, CachedArtifact>>> = Mutex::new(None);

/// Fetches the index and its signature and checks both. Never cached here.
async fn fetch_index(engine: &Engine, c: &Config) -> Result<Loaded> {
    let must_sign = signed(c);
    let key = match (&c.key, must_sign) {
        (Some(k), _) => Some(
            rules::decode_key(k)
                .map_err(|e| Failure::new(502, "index_signature", format!("MAJAN_MARKETPLACE_KEY: {e}")))?,
        ),
        (None, true) => {
            return Err(Failure::new(
                502,
                "index_signature",
                "MAJAN_MARKETPLACE_KEY is not set (set MAJAN_MARKETPLACE_UNSIGNED=true for local development only)",
            )
            .into());
        }
        (None, false) => None,
    };
    let bytes = fetch::get(&c.index, guard(c, rules::MAX_INDEX_BYTES as u64))
        .await
        .map_err(|e| Failure::new(502, "index_unreachable", format!("the index cannot be fetched: {e}")))?;
    if let Some(key) = key {
        let sig = fetch::get(
            &rules::signature_url(&c.index),
            guard(c, rules::MAX_SIGNATURE_BYTES as u64),
        )
        .await
        .map_err(|e| {
            Failure::new(
                502,
                "index_signature",
                format!("the index signature cannot be fetched: {e}"),
            )
        })?;
        let sig = rules::decode_signature(&sig).map_err(|e| Failure::new(502, "index_signature", e))?;
        if !verify(&key, &bytes, &sig) {
            return Err(Failure::new(502, "index_signature", "the index signature does not verify").into());
        }
    }
    let index = rules::parse_index(&bytes, c.allow_private).map_err(|e| Failure::new(502, "index_invalid", e))?;
    let at = match &index.updated_at {
        Some(t) => Some(
            sqlx::types::chrono::DateTime::parse_from_rfc3339(t)
                .map_err(|_| Failure::new(502, "index_invalid", "`updated_at` must be an RFC 3339 time"))?
                .timestamp_millis(),
        ),
        None => None,
    };
    accept_fresh(engine, &c.index, at).await?;
    Ok(Loaded {
        index,
        signed: key.is_some(),
    })
}

/// Checks the index time against the newest one accepted for this URL and
/// records it, under a row lock so two refreshes cannot both move it.
async fn accept_fresh(engine: &Engine, url: &str, at: Option<i64>) -> Result<()> {
    let db = |e: sqlx::Error| Error::Other(laravel::Error::msg(e.to_string()));
    let mut tx = engine.pool().begin().await.map_err(db)?;
    sqlx::query("INSERT INTO majan_settings (key, value) VALUES ($1, '{}'::jsonb) ON CONFLICT (key) DO NOTHING")
        .bind(FRESHNESS_KEY)
        .execute(&mut *tx)
        .await
        .map_err(db)?;
    let sqlx::types::Json(mut seen): sqlx::types::Json<serde_json::Map<String, Value>> =
        sqlx::query_scalar("SELECT value FROM majan_settings WHERE key = $1 FOR UPDATE")
            .bind(FRESHNESS_KEY)
            .fetch_one(&mut *tx)
            .await
            .map_err(db)?;
    let accepted = seen.get(url).and_then(Value::as_i64);
    rules::check_fresh(accepted, at).map_err(|e| Failure::new(502, "index_stale", e))?;
    if let Some(at) = at
        && accepted.is_none_or(|a| at > a)
    {
        seen.insert(url.to_owned(), json!(at));
        sqlx::query("UPDATE majan_settings SET value = $2, updated_at = now() WHERE key = $1")
            .bind(FRESHNESS_KEY)
            .bind(sqlx::types::Json(&seen))
            .execute(&mut *tx)
            .await
            .map_err(db)?;
    }
    tx.commit().await.map_err(db)?;
    Ok(())
}

/// The verified index, from the 5-minute cache unless `refresh`. A failed
/// fetch drops the cached one, so nothing keeps using an index that can no
/// longer be confirmed.
pub async fn index(engine: &Engine, c: &Config, refresh: bool) -> Result<Arc<Loaded>> {
    if !refresh
        && let Some((url, at, loaded)) = INDEX.lock().map(|g| g.clone()).unwrap_or(None)
        && url == c.index
        && at.elapsed() < INDEX_TTL
    {
        return Ok(loaded);
    }
    let loaded = match fetch_index(engine, c).await {
        Ok(l) => Arc::new(l),
        Err(e) => {
            if let Ok(mut g) = INDEX.lock() {
                *g = None;
            }
            return Err(e);
        }
    };
    if let Ok(mut g) = INDEX.lock() {
        *g = Some((c.index.clone(), Instant::now(), loaded.clone()));
    }
    Ok(loaded)
}

/// The release `version` of plugin `id`, or 404 `not_found`.
fn find<'a>(index: &'a Index, id: &str, version: &str) -> Result<&'a Release> {
    index.entry(id).and_then(|e| e.release(version)).ok_or_else(|| {
        Failure::new(
            404,
            "not_found",
            format!("{id} {version} is not in the marketplace index"),
        )
        .into()
    })
}

fn cached_artifact(id: &str, r: &Release) -> Option<Plugin> {
    let g = ARTIFACTS.lock().ok()?;
    let hit = g.as_ref()?.get(&r.sha256)?;
    if hit.at.elapsed() >= ARTIFACT_TTL {
        return None;
    }
    // Two entries may share a sha256: the cached manifest must still be this one.
    rules::check_identity(id, r, &hit.plugin).ok()?;
    Some(hit.plugin.clone())
}

fn remember_artifact(r: &Release, plugin: &Plugin) {
    let Ok(mut g) = ARTIFACTS.lock() else { return };
    let map = g.get_or_insert_with(HashMap::new);
    map.retain(|_, a| a.at.elapsed() < ARTIFACT_TTL);
    map.remove(&r.sha256);
    // Oldest first, until the new one fits under the byte cap.
    while map.values().map(|a| a.size).sum::<u64>() + r.size > MAX_CACHED_BYTES {
        let Some(oldest) = map.iter().min_by_key(|(_, a)| a.at).map(|(k, _)| k.clone()) else {
            break;
        };
        map.remove(&oldest);
    }
    map.insert(
        r.sha256.clone(),
        CachedArtifact {
            at: Instant::now(),
            plugin: plugin.clone(),
            size: r.size,
        },
    );
}

/// Fetches and verifies the artifact of `id` at release `r` (or takes it from the cache).
async fn artifact(c: &Config, id: &str, r: &Release) -> Result<Plugin> {
    if let Some(hit) = cached_artifact(id, r) {
        return Ok(hit);
    }
    let bytes = fetch::get(&r.url, guard(c, rules::artifact_cap(r)))
        .await
        .map_err(|e| {
            Failure::new(
                502,
                "artifact_unreachable",
                format!("the plugin cannot be fetched: {e}"),
            )
        })?;
    let plugin = rules::check_artifact(id, r, &bytes).map_err(|e| Failure::new(502, "artifact_invalid", e))?;
    remember_artifact(r, &plugin);
    Ok(plugin)
}

/// `installed` of a listed plugin.
async fn installed(engine: &Engine) -> laravel::Result<HashMap<String, Value>> {
    let rows: Vec<(String, String, bool, Option<sqlx::types::Json<Value>>)> =
        sqlx::query_as("SELECT id, version, enabled, origin FROM majan_plugins")
            .fetch_all(engine.pool())
            .await
            .map_err(|e| laravel::Error::msg(e.to_string()))?;
    Ok(rows
        .into_iter()
        .map(|(id, version, enabled, origin)| {
            let sha = origin
                .as_ref()
                .and_then(|o| o.0.get("sha256").and_then(Value::as_str).map(str::to_owned));
            (
                id,
                json!({
                    "version": version,
                    "enabled": enabled,
                    "from_marketplace": origin.is_some(),
                    "sha256": sha,
                }),
            )
        })
        .collect())
}

/// `GET /admin/marketplace`.
pub async fn list(engine: &Engine, refresh: bool) -> Result<Value> {
    let Some(c) = config() else {
        return Ok(json!({ "enabled": false }));
    };
    let loaded = index(engine, &c, refresh).await?;
    let mut installed = installed(engine).await?;
    let plugins: Vec<Value> = loaded
        .index
        .plugins
        .iter()
        .map(|e| {
            let mut v = serde_json::to_value(e).unwrap_or(Value::Null);
            v["latest"] = json!(e.latest().map(|r| r.version.as_str()));
            v["installed"] = installed.remove(&e.id).unwrap_or(Value::Null);
            v
        })
        .collect();
    Ok(json!({
        "enabled": true,
        "signed": loaded.signed,
        "index": { "name": loaded.index.name, "updated_at": loaded.index.updated_at },
        "plugins": plugins,
    }))
}

fn label(m: &std::collections::BTreeMap<String, String>) -> Value {
    json!(m)
}

/// `GET /admin/marketplace/{id}/{version}`: what an install would add, before installing.
pub async fn details(engine: &Engine, id: &str, version: &str) -> Result<Value> {
    let c = require_config()?;
    let loaded = index(engine, &c, false).await?;
    let r = find(&loaded.index, id, version)?;
    let plugin = artifact(&c, id, r).await?;
    let panel = plugin.panel.as_ref().map(|p| {
        json!({
            "interfaces": p.interfaces.iter().map(|(name, i)| json!({
                "name": name, "label": label(&i.label), "types": i.types,
            })).collect::<Vec<_>>(),
            "layouts": p.layouts.iter().map(|(name, l)| json!({
                "name": name, "label": label(&l.label),
            })).collect::<Vec<_>>(),
            "modules": p.modules.iter().map(|(name, m)| json!({
                "name": name, "label": label(&m.label), "icon": m.icon,
            })).collect::<Vec<_>>(),
            "access": { "read": p.access.read, "write": p.access.write },
        })
    });
    Ok(json!({
        "id": plugin.id,
        "version": plugin.version,
        "sha256": r.sha256,
        "size": r.size,
        "operations": plugin.operations.keys().collect::<Vec<_>>(),
        "panel": panel,
    }))
}

/// What an install did, for the audit and the caller.
#[derive(Debug, Clone)]
pub struct Installed {
    pub id: String,
    pub version: String,
    pub sha256: String,
}

/// Installs `id` at `version` from the index (latest when `None`) through the
/// plugin save path. `expected` is the sha256 the admin reviewed: when it is
/// not the release in the index now, nothing is installed (409 `changed`).
/// `actor` goes to the audit (`admin:<id>` or `cli`).
pub async fn install(
    engine: &Engine,
    id: &str,
    version: Option<&str>,
    expected: Option<&str>,
    actor: &str,
    ip: Option<String>,
) -> Result<Installed> {
    if let Some(sha) = expected
        && !rules::sha_ok(sha)
    {
        return Err(Failure::invalid("`sha256` must be 64 lowercase hex digits").into());
    }
    if let Some(name) = super::branches::current() {
        return Err(Failure::new(
            409,
            "branch",
            format!("this server runs branch `{name}`; install plugins on its parent and promote"),
        )
        .into());
    }
    let c = require_config()?;
    let loaded = index(engine, &c, false).await?;
    let version = match version {
        Some(v) => v.to_owned(),
        None => loaded
            .index
            .entry(id)
            .and_then(|e| e.latest())
            .map(|r| r.version.clone())
            .ok_or_else(|| Failure::new(404, "not_found", format!("{id} is not in the marketplace index")))?,
    };
    let r = find(&loaded.index, id, &version)?;
    if let Some(sha) = expected
        && sha != r.sha256
    {
        return Err(Failure::new(
            409,
            "changed",
            format!("{id} {version} changed in the index since it was reviewed; review it again"),
        )
        .into());
    }
    // Refuse a downgrade before fetching; the save checks again under its lock.
    if let Some(current) = plugins::load(engine, id).await?
        && rules::is_downgrade(&current.plugin.version, &version)
    {
        return Err(downgrade(&current.plugin.version, &version).into());
    }
    let plugin = artifact(&c, id, r).await?;
    let origin = json!({
        "index": c.index,
        "sha256": r.sha256,
        "version": r.version,
        "installed_at": sqlx::types::chrono::Utc::now().format("%Y-%m-%dT%H:%M:%SZ").to_string(),
    });
    let audit = AuditEntry {
        actor: actor.to_owned(),
        action: "marketplace_install".into(),
        collection: "majan_plugins".into(),
        item: None,
        ip,
        payload: Some(json!({ "id": id, "version": r.version, "sha256": r.sha256 })),
    };
    plugins::save_from(engine, &plugin, Some(plugins::FromMarket { origin: &origin, audit }))
        .await
        .map_err(|e| match e {
            Refused::Downgrade { installed } => Error::Coded(downgrade(&installed, &version)),
            Refused::Error(e) => Error::Other(e),
        })?;
    Ok(Installed {
        id: id.to_owned(),
        version: r.version.clone(),
        sha256: r.sha256.clone(),
    })
}

fn downgrade(installed: &str, target: &str) -> Failure {
    Failure::new(
        422,
        "downgrade",
        format!("version {installed} is installed; installing {target} would go back"),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    // Generated once with node:crypto (Ed25519, raw keys).
    const KEY: &str = "IKKtD8VvnfeOTaabMB+1KZx182SIG38qWWDWKpmeZMI=";
    const MESSAGE: &[u8] = b"{\"format\":1,\"plugins\":[]}";
    const SIG: &str = "RMGL2SDaRyH36uT9wHG7MVPFPTpyEwm6QHKJxBjk056PTUroBi0vm2hdXihvcQWP2fvYw2mjqhHFO02I0ceYAQ==";

    fn key() -> [u8; 32] {
        rules::decode_key(KEY).unwrap()
    }

    fn sig() -> [u8; 64] {
        rules::decode_signature(SIG.as_bytes()).unwrap()
    }

    #[test]
    fn verifies_a_known_signature() {
        assert!(verify(&key(), MESSAGE, &sig()));
    }

    #[test]
    fn refuses_a_changed_message_signature_or_key() {
        assert!(!verify(&key(), b"{\"format\":1,\"plugins\":[] }", &sig()));
        let mut bad = sig();
        bad[10] ^= 1;
        assert!(!verify(&key(), MESSAGE, &bad));
        let mut other = key();
        other[0] ^= 1;
        assert!(!verify(&other, MESSAGE, &sig()));
        assert!(!verify(&[0u8; 32], MESSAGE, &sig()));
    }

    #[test]
    fn signing_is_required_unless_unsigned_and_no_key() {
        let c = |key: Option<&str>, unsigned| Config {
            index: "https://e.com/index.json".into(),
            key: key.map(str::to_owned),
            unsigned,
            allow_private: false,
        };
        assert!(signed(&c(None, false)));
        assert!(!signed(&c(None, true)));
        assert!(signed(&c(Some(KEY), true)));
        assert!(signed(&c(Some(KEY), false)));
    }

    #[test]
    fn failure_body_has_message_and_code() {
        let f = Failure::new(502, "index_signature", "bad");
        assert_eq!(f.body(), json!({"message": "bad", "code": "index_signature"}));
    }
}
