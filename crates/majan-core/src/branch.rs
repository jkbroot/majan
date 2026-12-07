//! Database branches: a copy of Majan's schemas in another database of the
//! same cluster, for trying model changes (a preview environment) before
//! promoting them to the main database.
//!
//! This module holds the pure rules: branch names, the database name, which
//! tables keep their rows, and the checks that keep a branch from sharing
//! `APP_KEY` or Redis with its parent.

use std::collections::BTreeSet;

use hmac::Mac;
use serde::{Deserialize, Serialize};
use sha2::Digest;

use crate::error::{CoreError, CoreResult};

/// Separates the main database name from the branch name.
pub const INFIX: &str = "__br_";
/// The registry of branches, in the main database.
pub const REGISTRY: &str = "majan_branches";
/// The one-row table written into a branch database. Its presence makes a
/// server process a branch.
pub const MARKER: &str = "majan_branch";

const NAME_MAX: usize = 30;
const DB_MAX: usize = 63; // PostgreSQL's NAMEDATALEN - 1

fn bad(msg: impl Into<String>) -> CoreError {
    CoreError::InvalidValue {
        field: "name".into(),
        reason: msg.into(),
    }
}

/// A branch name: `^[a-z][a-z0-9_]{0,29}$`.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize)]
#[serde(transparent)]
pub struct Name(String);

impl Name {
    pub fn parse(name: &str) -> CoreResult<Self> {
        let b = name.as_bytes();
        let valid = !b.is_empty()
            && b.len() <= NAME_MAX
            && b[0].is_ascii_lowercase()
            && b.iter()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || *c == b'_');
        if valid {
            Ok(Self(name.to_owned()))
        } else {
            Err(bad(
                "a branch name starts with a letter and has at most 30 lowercase letters, digits and _",
            ))
        }
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// The branch database: `<main>__br_<name>`. The main name may hold ASCII
/// letters, digits and `_` only, and the result fits PostgreSQL's 63 bytes.
pub fn database_name(main: &str, name: &Name) -> CoreResult<String> {
    if main.is_empty() || !main.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_') {
        return Err(CoreError::InvalidConfig(
            "branches need a database name of ASCII letters, digits and _".into(),
        ));
    }
    if main.contains(INFIX) {
        return Err(CoreError::InvalidConfig("this database is already a branch".into()));
    }
    let db = format!("{main}{INFIX}{}", name.as_str());
    if db.len() > DB_MAX {
        return Err(bad(format!(
            "the database name `{db}` is longer than {DB_MAX} bytes; use a shorter branch name"
        )));
    }
    Ok(db)
}

/// True for a database name made by [`database_name`].
pub fn looks_like_branch(database: &str) -> bool {
    database.contains(INFIX)
}

/// A database name as a quoted SQL identifier. Names from [`database_name`]
/// hold no quote, but quoting doubles any anyway.
pub fn quote(database: &str) -> String {
    format!("\"{}\"", database.replace('"', "\"\""))
}

/// `DATABASE_URL` with its database swapped for `database`; credentials,
/// host and query options (such as `options=-csearch_path=...`) are kept.
pub fn database_url(database_url: &str, database: &str) -> CoreResult<String> {
    let mut url =
        url::Url::parse(database_url).map_err(|_| CoreError::InvalidConfig("DATABASE_URL is not a URL".into()))?;
    if !matches!(url.scheme(), "postgres" | "postgresql") {
        return Err(CoreError::InvalidConfig(
            "DATABASE_URL must be a postgres:// URL".into(),
        ));
    }
    if !database.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_') {
        return Err(CoreError::InvalidConfig("bad database name".into()));
    }
    url.set_path(&format!("/{database}"));
    Ok(url.into())
}

/// How much data a branch takes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Data {
    /// Configuration only: the model, roles, policies, flows, settings,
    /// admins. Collections are empty.
    #[default]
    Model,
    /// Configuration and content: collections, app users, files.
    Copy,
}

impl Data {
    pub fn parse(s: Option<&str>) -> CoreResult<Self> {
        match s {
            None | Some("model") => Ok(Data::Model),
            Some("copy") => Ok(Data::Copy),
            Some(_) => Err(CoreError::InvalidValue {
                field: "data".into(),
                reason: "must be `model` or `copy`".into(),
            }),
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Data::Model => "model",
            Data::Copy => "copy",
        }
    }
}

/// Which kind of schema a table lives in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum SchemaKind {
    /// The schema Majan is installed in.
    Main,
    /// A `majan_tenant_<id>` schema (collection tables only).
    Tenant,
}

/// System tables whose rows every branch takes: what a preview needs to run
/// and to be signed in to. No session, token, key or challenge is here.
pub const ALWAYS: &[&str] = &[
    "migrations",
    "majan_collections",
    "majan_settings",
    "majan_roles",
    "majan_policies",
    "majan_policy_attachments",
    "majan_permissions",
    "majan_admins",
    "majan_admin_identities",
    "majan_bookmarks",
    "majan_dashboards",
    "majan_endpoints",
    "majan_flows",
    "majan_panels",
    "majan_plugins",
    "majan_tenants",
    "majan_oidc_clients",
];

/// System tables a copy branch also takes.
pub const COPY_SYSTEM: &[&str] = &[
    "majan_files",
    "majan_versions",
    "majan_comments",
    "majan_user_identities",
];

/// Tables outside the `majan_` prefix that never carry rows into a branch:
/// queues, and the framework's sessions, caches and tokens.
pub const NEVER: &[&str] = &[
    "jobs",
    "failed_jobs",
    "job_batches",
    "sessions",
    "cache",
    "cache_locks",
    "password_reset_tokens",
    "personal_access_tokens",
];

/// Whether a table's rows go into the branch. Deny by default: a system
/// table not listed above (sessions, tokens, keys, logs, runs, uploads,
/// shares, and any added later) is copied without its rows.
pub fn keeps(kind: SchemaKind, table: &str, data: Data) -> bool {
    if ALWAYS.contains(&table) && kind == SchemaKind::Main {
        return true;
    }
    if data == Data::Model {
        return false;
    }
    match kind {
        SchemaKind::Tenant => true,
        SchemaKind::Main if table.starts_with(crate::ident::SYSTEM_PREFIX) => COPY_SYSTEM.contains(&table),
        SchemaKind::Main => !NEVER.contains(&table),
    }
}

/// A foreign key: (schema kind, table) references (schema kind, table).
pub type Reference<'a> = ((SchemaKind, &'a str), (SchemaKind, &'a str));

/// Foreign keys from a table that keeps its rows to one that does not. Its
/// rows would point at nothing, and the restore fails when it adds the
/// constraint; a branch with any of these is refused.
pub fn dangling<'a>(references: &[Reference<'a>], data: Data) -> Vec<(&'a str, &'a str)> {
    let mut out: BTreeSet<(&str, &str)> = BTreeSet::new();
    for ((fk, from), (tk, to)) in references {
        if keeps(*fk, from, data) && !keeps(*tk, to, data) {
            out.insert((from, to));
        }
    }
    out.into_iter().collect()
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// A check value of `APP_KEY` stored in the branch marker: an HMAC of a
/// fixed label keyed by the key, never the key. A branch started with the
/// parent's key makes the same value and is refused.
pub fn key_check(app_key: &str) -> String {
    let mut m = <hmac::Hmac<sha2::Sha256> as Mac>::new_from_slice(app_key.as_bytes()).expect("any key length");
    m.update(b"majan-branch:app-key");
    hex(&m.finalize().into_bytes())
}

/// The Redis database a URL names, without credentials: scheme, host, port
/// (6379 by default) and database number (0 by default).
pub fn redis_target(redis_url: &str) -> String {
    let raw = redis_url.trim();
    let raw = if raw.is_empty() { "redis://127.0.0.1:6379" } else { raw };
    let Ok(url) = url::Url::parse(raw) else {
        return raw.to_owned();
    };
    let host = match url.host_str().unwrap_or("").to_ascii_lowercase() {
        h if h.is_empty() || h == "localhost" || h == "[::1]" => "127.0.0.1".to_owned(),
        h => h,
    };
    let port = url.port().unwrap_or(6379);
    let db = url
        .path()
        .trim_matches('/')
        .parse::<u32>()
        .ok()
        .or_else(|| {
            url.query_pairs()
                .find(|(k, _)| k == "db")
                .and_then(|(_, v)| v.parse().ok())
        })
        .unwrap_or(0);
    let scheme = match url.scheme() {
        "rediss" => "rediss",
        _ => "redis",
    };
    format!("{scheme}://{host}:{port}/{db}")
}

/// A check value of the Redis database (see [`redis_target`]): a branch on
/// the parent's Redis database is refused.
pub fn redis_check(redis_url: &str) -> String {
    hex(&sha2::Sha256::digest(
        format!("majan-branch:redis:{}", redis_target(redis_url)).as_bytes(),
    ))
}

/// Why a branch process may not start, or `None`. `previous_keys` is
/// `APP_PREVIOUS_KEYS` (comma separated): the parent's key may not be there
/// either, or the branch could read the parent's sealed values and tokens.
pub fn refuse_start(
    app_key: &str,
    previous_keys: &str,
    redis_url: &str,
    parent_key_check: &str,
    parent_redis_check: &str,
) -> Option<&'static str> {
    if app_key.trim().len() < 16 {
        return Some("a branch needs its own APP_KEY (it is empty or too short)");
    }
    if key_check(app_key) == parent_key_check {
        return Some("a branch must not use the APP_KEY of its parent; give it its own key");
    }
    if previous_keys
        .split(',')
        .map(str::trim)
        .filter(|k| !k.is_empty())
        .any(|k| key_check(k) == parent_key_check)
    {
        return Some("a branch must not list the APP_KEY of its parent in APP_PREVIOUS_KEYS");
    }
    if redis_check(redis_url) == parent_redis_check {
        return Some("a branch must not use the Redis database of its parent; give it another REDIS_URL database");
    }
    None
}

/// Console commands that never touch the database, so they start without
/// the branch check (`None` is `serve`, the default command).
pub fn command_skips_check(command: Option<&str>) -> bool {
    match command {
        None => false,
        Some(c) => c.starts_with('-') || matches!(c, "key:generate" | "list" | "help" | "route:list"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use SchemaKind::{Main, Tenant};

    #[test]
    fn names() {
        for ok in ["a", "feature_1", "x2", "abcdefghijabcdefghijabcdefghij"] {
            assert!(Name::parse(ok).is_ok(), "{ok}");
        }
        for bad in [
            "",
            "1a",
            "_a",
            "A",
            "a-b",
            "a b",
            "a;drop",
            "a\"b",
            "../a",
            "a/b",
            "a.b",
            "é",
            "abcdefghijabcdefghijabcdefghijk",
            "a\0",
        ] {
            assert!(Name::parse(bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn database_names() {
        let n = Name::parse("feat").unwrap();
        assert_eq!(database_name("majan", &n).unwrap(), "majan__br_feat");
        assert_eq!(database_name("My_DB2", &n).unwrap(), "My_DB2__br_feat");
        for bad in ["", "ma-jan", "ma jan", "a\"b", "db;x", "majan__br_x"] {
            assert!(database_name(bad, &n).is_err(), "{bad:?}");
        }
        let long = Name::parse("abcdefghijabcdefghijabcdefghij").unwrap();
        assert!(database_name(&"m".repeat(28), &long).is_ok()); // 28 + 5 + 30 = 63
        assert!(database_name(&"m".repeat(29), &long).is_err());
        assert!(looks_like_branch("majan__br_feat"));
        assert!(!looks_like_branch("majan"));
        assert_eq!(quote("a\"b"), "\"a\"\"b\"");
    }

    #[test]
    fn urls_keep_options() {
        let u = database_url(
            "postgres://u:p%40ss@db:5432/majan?options=-csearch_path%3Dcms&sslmode=require",
            "majan__br_x",
        )
        .unwrap();
        assert_eq!(
            u,
            "postgres://u:p%40ss@db:5432/majan__br_x?options=-csearch_path%3Dcms&sslmode=require"
        );
        assert!(database_url("mysql://u@h/db", "x").is_err());
        assert!(database_url("postgres://u@h/db", "x/../y").is_err());
    }

    #[test]
    fn data_modes() {
        assert_eq!(Data::parse(None).unwrap(), Data::Model);
        assert_eq!(Data::parse(Some("copy")).unwrap(), Data::Copy);
        assert!(Data::parse(Some("all")).is_err());
        assert_eq!(serde_json::to_string(&Data::Copy).unwrap(), "\"copy\"");
    }

    #[test]
    fn secrets_never_carry_rows() {
        for t in [
            "majan_admin_tokens",
            "majan_app_tokens",
            "majan_api_keys",
            "majan_auth_challenges",
            "majan_email_challenges",
            "majan_otp_challenges",
            "majan_mcp_grants",
            "majan_mcp_clients",
            "majan_oidc_keys",
            "majan_oidc_tokens",
            "majan_passkeys",
            "majan_shares",
            "majan_uploads",
            "majan_flow_runs",
            "majan_notifications",
            "majan_activity",
            "majan_revisions",
            "majan_request_logs",
            "majan_branches",
            "majan_branch",
            "majan_something_new",
            "jobs",
            "failed_jobs",
            "sessions",
            "personal_access_tokens",
        ] {
            for d in [Data::Model, Data::Copy] {
                assert!(!keeps(Main, t, d), "{t} {d:?}");
            }
        }
    }

    #[test]
    fn modes() {
        for t in ALWAYS {
            assert!(keeps(Main, t, Data::Model));
            assert!(keeps(Main, t, Data::Copy));
        }
        for t in [
            "articles",
            "users",
            "article_topic",
            "majan_files",
            "majan_versions",
            "majan_comments",
        ] {
            assert!(!keeps(Main, t, Data::Model), "{t}");
            assert!(keeps(Main, t, Data::Copy), "{t}");
        }
        assert!(!keeps(Tenant, "articles", Data::Model));
        assert!(keeps(Tenant, "articles", Data::Copy));
        // A tenant schema holding a table named like a system one is still data.
        assert!(!keeps(Tenant, "migrations", Data::Model));
    }

    /// The foreign keys of the system tables (from the migrations) and of a
    /// typical model: no kept row may point at an emptied table.
    #[test]
    fn foreign_keys_stay_whole() {
        let system = [
            ("majan_admin_identities", "majan_admins"),
            ("majan_bookmarks", "majan_admins"),
            ("majan_comments", "majan_admins"),
            ("majan_comments", "majan_tenants"),
            ("majan_mcp_grants", "majan_admins"),
            ("majan_mcp_grants", "majan_tenants"),
            ("majan_oidc_clients", "majan_admins"),
            ("majan_oidc_clients", "majan_tenants"),
            ("majan_oidc_tokens", "majan_oidc_clients"),
            ("majan_oidc_tokens", "majan_tenants"),
            ("majan_oidc_tokens", "users"),
            ("majan_panels", "majan_admins"),
            ("majan_passkeys", "users"),
            ("majan_settings", "majan_admins"),
            ("majan_shares", "majan_admins"),
            ("majan_shares", "majan_tenants"),
            ("majan_uploads", "majan_files"),
            ("majan_uploads", "majan_tenants"),
            ("majan_user_identities", "users"),
            // Collections, junctions and relations to built-in tables.
            ("article_topic", "articles"),
            ("article_topic", "topics"),
            ("articles", "majan_files"),
            ("articles", "writers"),
            ("articles", "users"),
            ("order_items", "orders"),
            ("order_items", "products"),
            ("products", "categories"),
            ("products", "majan_files"),
        ];
        let mut refs: Vec<Reference> = system.iter().map(|(a, b)| ((Main, *a), (Main, *b))).collect();
        refs.push(((Tenant, "articles"), (Main, "majan_files")));
        refs.push(((Tenant, "articles"), (Main, "users")));
        refs.push(((Tenant, "article_topic"), (Tenant, "articles")));
        for d in [Data::Model, Data::Copy] {
            assert!(dangling(&refs, d).is_empty(), "{d:?}: {:?}", dangling(&refs, d));
        }
        // A kept table pointing at an emptied one is caught.
        let bad: Vec<Reference> = vec![((Main, "majan_settings"), (Main, "majan_admin_tokens"))];
        assert_eq!(
            dangling(&bad, Data::Copy),
            vec![("majan_settings", "majan_admin_tokens")]
        );
        let bad: Vec<Reference> = vec![((Main, "articles"), (Main, "majan_shares"))];
        assert_eq!(dangling(&bad, Data::Copy), vec![("articles", "majan_shares")]);
        assert!(dangling(&bad, Data::Model).is_empty());
    }

    #[test]
    fn key_checks_hide_the_key() {
        let k = "base64:0123456789abcdef0123456789abcdef";
        let c = key_check(k);
        assert_eq!(c.len(), 64);
        assert!(!c.contains("0123456789abcdef"));
        assert_eq!(c, key_check(k));
        assert_ne!(c, key_check("base64:another-key-0000000000000000"));
    }

    #[test]
    fn redis_targets() {
        let same = [
            "redis://redis:6379",
            "redis://redis:6379/0",
            "redis://redis",
            "redis://REDIS:6379/",
            "redis://:secret@redis:6379/0",
            "redis://user:other@redis/0",
        ];
        for u in same {
            assert_eq!(redis_target(u), "redis://redis:6379/0", "{u}");
            assert_eq!(redis_check(u), redis_check("redis://redis:6379"));
        }
        assert_eq!(redis_target(""), "redis://127.0.0.1:6379/0");
        assert_eq!(redis_target("redis://localhost"), "redis://127.0.0.1:6379/0");
        assert_ne!(redis_check("redis://redis:6379/1"), redis_check("redis://redis:6379"));
        assert_ne!(redis_check("redis://redis:6380"), redis_check("redis://redis:6379"));
        assert_ne!(redis_check("redis://other:6379"), redis_check("redis://redis:6379"));
        assert!(!redis_check("redis://:secret@redis:6379").contains("secret"));
    }

    #[test]
    fn start_checks() {
        let parent = "base64:parent-key-000000000000000000";
        let own = "base64:branch-key-000000000000000000";
        let (kc, rc) = (key_check(parent), redis_check("redis://redis:6379"));
        assert!(refuse_start(parent, "", "redis://redis:6379/1", &kc, &rc).is_some());
        assert!(refuse_start(own, "", "redis://redis:6379/0", &kc, &rc).is_some());
        assert!(refuse_start("", "", "redis://redis:6379/1", &kc, &rc).is_some());
        assert!(refuse_start("short", "", "redis://redis:6379/1", &kc, &rc).is_some());
        assert!(
            refuse_start(
                own,
                &format!("base64:old-000000000000000000, {parent}"),
                "redis://redis:6379/1",
                &kc,
                &rc
            )
            .is_some()
        );
        assert!(refuse_start(own, "base64:old-000000000000000000,", "redis://redis:6379/1", &kc, &rc).is_none());
        assert!(refuse_start(own, "", "redis://redis:6379/1", &kc, &rc).is_none());
    }

    #[test]
    fn commands_that_skip_the_check() {
        for c in ["key:generate", "list", "help", "--help", "-V", "route:list"] {
            assert!(command_skips_check(Some(c)), "{c}");
        }
        for c in [
            None,
            Some("serve"),
            Some("schedule:work"),
            Some("queue:work"),
            Some("migrate"),
            Some("branch:list"),
        ] {
            assert!(!command_skips_check(c), "{c:?}");
        }
    }
}
