//! Effective access from Access Policies.
//!
//! Policies are attached to roles (per scope: `panel` for admins, `app` for
//! application users) and directly to individual users. The pure rules live in
//! `majan_core::access`; this module loads them and stores edits.

use std::collections::BTreeMap;
use std::time::{SystemTime, UNIX_EPOCH};

use majan_core::access::{self, Policy, RequestFacts, Role};
use majan_core::channel::ChannelGrant;
use majan_core::permission::{Principal, Rule};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sqlx::Row;

use super::engine::Engine;

fn db(e: sqlx::Error) -> laravel::Error {
    laravel::Error::msg(e.to_string())
}

/// What a principal may do on this request.
#[derive(Debug, Clone, Default)]
pub struct Access {
    /// Super admin or a policy with `admin_access`: every permission.
    pub full: bool,
    /// May use the panel.
    pub panel: bool,
    pub rules: Vec<Rule>,
    pub policies: Vec<String>,
    /// WebSocket channel grants (`full` allows every channel).
    pub channels: Vec<ChannelGrant>,
}

/// `(scope, principal kind)` for a principal: roles and attachments are per scope.
fn scope_of(p: &Principal) -> (&'static str, &'static str) {
    match p {
        Principal::Admin { .. } => ("panel", "admin"),
        _ => ("app", "user"),
    }
}

fn utc_hour() -> u8 {
    let secs = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
    ((secs / 3600) % 24) as u8
}

/// Every policy with its rules.
pub async fn load_policies(engine: &Engine) -> laravel::Result<BTreeMap<String, Policy>> {
    let rows = sqlx::query(
        "SELECT p.key, p.name, p.admin_access, p.panel_access, p.ip_allowlist, p.enforce_2fa, p.active_hours, p.channels,
                COALESCE((SELECT json_agg(json_build_object('collection', r.collection, 'action', r.action,
                    'fields', r.fields, 'filter', r.filter, 'presets', COALESCE(r.presets, '{}'::jsonb)) ORDER BY r.id)
                  FROM majan_permissions r WHERE r.policy_key = p.key), '[]'::json) AS rules
         FROM majan_policies p ORDER BY p.name",
    )
    .fetch_all(engine.pool())
    .await
    .map_err(db)?;
    let mut out = BTreeMap::new();
    for r in rows {
        let ip: Option<sqlx::types::Json<Vec<String>>> = r.try_get("ip_allowlist").map_err(db)?;
        let hours: Option<sqlx::types::Json<(u8, u8)>> = r.try_get("active_hours").map_err(db)?;
        let rules: sqlx::types::Json<Vec<Rule>> = r.try_get("rules").map_err(db)?;
        let channels: sqlx::types::Json<Vec<ChannelGrant>> = r.try_get("channels").map_err(db)?;
        let key: String = r.try_get("key").map_err(db)?;
        out.insert(
            key.clone(),
            Policy {
                id: key,
                name: r.try_get("name").map_err(db)?,
                admin_access: r.try_get("admin_access").map_err(db)?,
                panel_access: r.try_get("panel_access").map_err(db)?,
                ip_allowlist: ip.map(|j| j.0).unwrap_or_default(),
                enforce_2fa: r.try_get("enforce_2fa").map_err(db)?,
                active_hours: hours.map(|j| j.0),
                rules: rules.0,
                channels: channels.0,
            },
        );
    }
    Ok(out)
}

/// Roles of a scope, each with the policies attached to it.
pub async fn load_roles(engine: &Engine, scope: &str) -> laravel::Result<BTreeMap<String, Role>> {
    let kind = if scope == "panel" { "admin" } else { "user" };
    let rows = sqlx::query(
        "SELECT r.name, r.parent,
                COALESCE((SELECT json_agg(a.policy_key ORDER BY a.policy_key) FROM majan_policy_attachments a
                  WHERE a.role = r.name AND a.principal_kind = $2 AND a.principal_id IS NULL), '[]'::json) AS policies
         FROM majan_roles r WHERE r.scope = $1 ORDER BY r.name",
    )
    .bind(scope)
    .bind(kind)
    .fetch_all(engine.pool())
    .await
    .map_err(db)?;
    rows.into_iter()
        .map(|r| {
            let name: String = r.try_get("name").map_err(db)?;
            let policies: sqlx::types::Json<Vec<String>> = r.try_get("policies").map_err(db)?;
            Ok((name.clone(), Role { name, parent: r.try_get("parent").map_err(db)?, policies: policies.0 }))
        })
        .collect()
}

pub async fn user_policies(engine: &Engine, kind: &str, id: i64) -> laravel::Result<Vec<String>> {
    sqlx::query_scalar("SELECT policy_key FROM majan_policy_attachments WHERE principal_kind = $1 AND principal_id = $2 ORDER BY policy_key")
        .bind(kind)
        .bind(id)
        .fetch_all(engine.pool())
        .await
        .map_err(db)
}

/// Resolves what `principal` may do for a request coming from `ip`.
pub async fn resolve(engine: &Engine, principal: &Principal, ip: Option<&str>) -> laravel::Result<Access> {
    if let Principal::Admin { super_admin: true, .. } = principal {
        return Ok(Access { full: true, panel: true, ..Default::default() });
    }
    // A flow's service account gets exactly its policy (no roles, no guard-rails).
    if let Principal::Service { policy } = principal {
        let policies = load_policies(engine).await?;
        let Some(p) = policies.get(policy) else { return Ok(Access::default()) };
        return Ok(Access {
            full: p.admin_access,
            panel: false,
            rules: p.rules.clone(),
            policies: vec![p.id.clone()],
            channels: p.channels.clone(),
        });
    }
    let (scope, kind) = scope_of(principal);
    let roles = load_roles(engine, scope).await?;
    let policies = load_policies(engine).await?;
    let direct = match principal.id() {
        Some(id) => user_policies(engine, kind, id).await?,
        None => vec![],
    };
    // An unknown role grants nothing rather than failing the request.
    let user_roles: Vec<String> = Some(principal.role().to_owned()).filter(|r| roles.contains_key(r)).into_iter().collect();
    let two_factor = matches!(principal, Principal::Admin { .. }) && laravel::context::get_hidden::<bool>("majan.two_factor").unwrap_or(false);
    let facts = RequestFacts { ip: ip.map(str::to_owned), two_factor_passed: two_factor, utc_hour: utc_hour() };
    let eff = access::resolve(&user_roles, &direct, &roles, &policies, &facts).map_err(crate::http::error::core)?;
    Ok(Access {
        full: eff.admin_access,
        panel: eff.panel_access,
        rules: eff.rules,
        policies: eff.policy_ids.into_iter().collect(),
        channels: eff.channels,
    })
}

// ---- editing ---------------------------------------------------------------

/// A policy as edited in the panel: the policy plus where it is attached.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PolicyInput {
    #[serde(flatten)]
    pub policy: Policy,
    /// Roles this policy is attached to, as `{scope, name}`.
    #[serde(default)]
    pub roles: Vec<RoleRef>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RoleRef {
    pub scope: String,
    pub name: String,
}

fn kind_for_scope(scope: &str) -> laravel::Result<&'static str> {
    match scope {
        "panel" => Ok("admin"),
        "app" => Ok("user"),
        _ => Err(laravel::abort_with(422, "scope must be panel or app")),
    }
}

/// Inserts or replaces a policy, its rules and its role attachments in one transaction.
pub async fn save_policy(engine: &Engine, input: &PolicyInput) -> laravel::Result<()> {
    let p = &input.policy;
    p.validate().map_err(crate::http::error::core)?;
    let mut tx = engine.pool().begin().await.map_err(db)?;
    sqlx::query(
        "INSERT INTO majan_policies (key, name, admin_access, panel_access, ip_allowlist, enforce_2fa, active_hours, channels, created_at, updated_at)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, now(), now())
         ON CONFLICT (key) DO UPDATE SET name = $2, admin_access = $3, panel_access = $4, ip_allowlist = $5,
           enforce_2fa = $6, active_hours = $7, channels = $8, updated_at = now()",
    )
    .bind(&p.id)
    .bind(p.name.trim())
    .bind(p.admin_access)
    .bind(p.panel_access)
    .bind(sqlx::types::Json(&p.ip_allowlist))
    .bind(p.enforce_2fa)
    .bind(p.active_hours.map(sqlx::types::Json))
    .bind(sqlx::types::Json(&p.channels))
    .execute(&mut *tx)
    .await
    .map_err(db)?;

    sqlx::query("DELETE FROM majan_permissions WHERE policy_key = $1").bind(&p.id).execute(&mut *tx).await.map_err(db)?;
    for r in &p.rules {
        let action = serde_json::to_value(r.action).map_err(|e| laravel::Error::msg(e.to_string()))?;
        sqlx::query(
            "INSERT INTO majan_permissions (scope, role, policy_key, collection, action, fields, filter, presets, created_at, updated_at)
             VALUES ('policy', '*', $1, $2, $3, $4, $5, $6, now(), now())",
        )
        .bind(&p.id)
        .bind(&r.collection)
        .bind(action.as_str().unwrap_or("read"))
        .bind(r.fields.as_ref().map(sqlx::types::Json))
        .bind(r.filter.as_ref().map(sqlx::types::Json))
        .bind(sqlx::types::Json(Value::Object(r.presets.clone())))
        .execute(&mut *tx)
        .await
        .map_err(db)?;
    }

    sqlx::query("DELETE FROM majan_policy_attachments WHERE policy_key = $1 AND principal_id IS NULL")
        .bind(&p.id)
        .execute(&mut *tx)
        .await
        .map_err(db)?;
    for role in &input.roles {
        let kind = kind_for_scope(&role.scope)?;
        sqlx::query(
            "INSERT INTO majan_policy_attachments (policy_key, role, principal_kind, created_at, updated_at)
             SELECT $1, $2, $3, now(), now() WHERE EXISTS (SELECT 1 FROM majan_roles WHERE scope = $4 AND name = $2)",
        )
        .bind(&p.id)
        .bind(&role.name)
        .bind(kind)
        .bind(&role.scope)
        .execute(&mut *tx)
        .await
        .map_err(db)?;
    }
    tx.commit().await.map_err(db)
}

pub async fn delete_policy(engine: &Engine, key: &str) -> laravel::Result<()> {
    if key == "administrator" {
        return Err(laravel::abort_with(422, "the administrator policy cannot be deleted"));
    }
    let mut tx = engine.pool().begin().await.map_err(db)?;
    for sql in [
        "DELETE FROM majan_permissions WHERE policy_key = $1",
        "DELETE FROM majan_policy_attachments WHERE policy_key = $1",
        "DELETE FROM majan_policies WHERE key = $1",
    ] {
        sqlx::query(sql).bind(key).execute(&mut *tx).await.map_err(db)?;
    }
    tx.commit().await.map_err(db)
}

#[derive(Debug, Clone, Deserialize)]
pub struct RoleInput {
    pub scope: String,
    pub name: String,
    #[serde(default)]
    pub parent: Option<String>,
}

pub async fn save_role(engine: &Engine, r: &RoleInput) -> laravel::Result<()> {
    kind_for_scope(&r.scope)?;
    majan_core::ident::Ident::parse(&r.name).map_err(crate::http::error::core)?;
    // Reject inheritance cycles before storing.
    let mut roles = load_roles(engine, &r.scope).await?;
    roles.insert(r.name.clone(), Role { name: r.name.clone(), parent: r.parent.clone(), policies: vec![] });
    access::role_chain(&roles, &r.name).map_err(crate::http::error::core)?;
    sqlx::query(
        "INSERT INTO majan_roles (scope, name, parent, created_at, updated_at) VALUES ($1, $2, $3, now(), now())
         ON CONFLICT (scope, name) DO UPDATE SET parent = $3, updated_at = now()",
    )
    .bind(&r.scope)
    .bind(&r.name)
    .bind(&r.parent)
    .execute(engine.pool())
    .await
    .map_err(db)?;
    Ok(())
}

pub async fn delete_role(engine: &Engine, scope: &str, name: &str) -> laravel::Result<()> {
    if (scope, name) == ("panel", "admin") || (scope, name) == ("app", "public") {
        return Err(laravel::abort_with(422, "this role is required by the system"));
    }
    let table = if scope == "panel" { "majan_admins" } else { "users" };
    let in_use: i64 = sqlx::query_scalar(sqlx::AssertSqlSafe(format!("SELECT COUNT(*) FROM {table} WHERE role = $1")))
        .bind(name)
        .fetch_one(engine.pool())
        .await
        .map_err(db)?;
    if in_use > 0 {
        return Err(laravel::abort_with(422, format!("{in_use} users still have this role")));
    }
    let kind = kind_for_scope(scope)?;
    let mut tx = engine.pool().begin().await.map_err(db)?;
    sqlx::query("DELETE FROM majan_policy_attachments WHERE role = $1 AND principal_kind = $2 AND principal_id IS NULL")
        .bind(name)
        .bind(kind)
        .execute(&mut *tx)
        .await
        .map_err(db)?;
    sqlx::query("UPDATE majan_roles SET parent = NULL WHERE scope = $1 AND parent = $2").bind(scope).bind(name).execute(&mut *tx).await.map_err(db)?;
    sqlx::query("DELETE FROM majan_roles WHERE scope = $1 AND name = $2").bind(scope).bind(name).execute(&mut *tx).await.map_err(db)?;
    // Views shared with a deleted panel role go with it: a new role of the
    // same name must not inherit them.
    if scope == "panel" {
        sqlx::query("DELETE FROM majan_bookmarks WHERE scope = 'role' AND role = $1").bind(name).execute(&mut *tx).await.map_err(db)?;
    }
    tx.commit().await.map_err(db)
}

/// Replaces the policies attached directly to one user.
pub async fn set_user_policies(engine: &Engine, kind: &str, id: i64, keys: &[String]) -> laravel::Result<()> {
    let mut tx = engine.pool().begin().await.map_err(db)?;
    sqlx::query("DELETE FROM majan_policy_attachments WHERE principal_kind = $1 AND principal_id = $2")
        .bind(kind)
        .bind(id)
        .execute(&mut *tx)
        .await
        .map_err(db)?;
    for key in keys {
        sqlx::query(
            "INSERT INTO majan_policy_attachments (policy_key, principal_kind, principal_id, created_at, updated_at)
             SELECT $1, $2, $3, now(), now() WHERE EXISTS (SELECT 1 FROM majan_policies WHERE key = $1)",
        )
        .bind(key)
        .bind(kind)
        .bind(id)
        .execute(&mut *tx)
        .await
        .map_err(db)?;
    }
    tx.commit().await.map_err(db)
}

/// All role attachments, for the policy editor.
pub async fn policy_roles(engine: &Engine) -> laravel::Result<Vec<(String, RoleRef)>> {
    let rows = sqlx::query(
        "SELECT a.policy_key, CASE a.principal_kind WHEN 'admin' THEN 'panel' ELSE 'app' END AS scope, a.role
         FROM majan_policy_attachments a WHERE a.principal_id IS NULL AND a.role IS NOT NULL",
    )
    .fetch_all(engine.pool())
    .await
    .map_err(db)?;
    rows.into_iter()
        .map(|r| {
            Ok((r.try_get("policy_key").map_err(db)?, RoleRef { scope: r.try_get("scope").map_err(db)?, name: r.try_get("role").map_err(db)? }))
        })
        .collect()
}
