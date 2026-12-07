//! Applying and exporting project templates.
//!
//! The pure rules (validation, conflicts, schema order) live in
//! `majan_core::template`; this service reads what exists, then writes through
//! the same services the panel uses, so every validator still runs.

use std::collections::{BTreeMap, BTreeSet};

use majan_core::access::Policy;
use majan_core::ddl::{Catalog, Planner, SchemaPlan};
use majan_core::ports::SchemaRepository;
use majan_core::template::{Existing, Preview, RoleRef, Template, TemplatePolicy, TemplateRole};
use serde_json::{Value, json};

use super::access::{self, PolicyInput, RoleInput};
use super::engine::Engine;
use crate::http::error;

fn db(e: sqlx::Error) -> laravel::Error {
    laravel::Error::msg(e.to_string())
}

/// Roles every install starts with (never exported or removed).
const DEFAULT_ROLES: &[(&str, &str)] = &[("panel", "admin"), ("app", "customer"), ("app", "public")];
/// The built-in full-access policy (never exported).
const ADMIN_POLICY: &str = "administrator";

async fn catalog(engine: &Engine) -> laravel::Result<Catalog> {
    Ok(engine
        .list()
        .await
        .map_err(error::port)?
        .into_iter()
        .map(|c| (c.name.to_string(), c))
        .chain(std::iter::once((
            majan_core::schema::FILES.to_owned(),
            majan_core::schema::files_collection(),
        )))
        .collect::<BTreeMap<_, _>>())
}

/// Maps a failed schema edit: planner refusals keep their status, DDL
/// failures are the template's to fix (422).
fn edit_error(e: super::engine::EditError) -> laravel::Error {
    match e {
        super::engine::EditError::Plan(e) => error::core(e),
        super::engine::EditError::Apply(e) => laravel::abort_with(422, e.to_string()),
    }
}

/// What one pass of `drop_collections` decided.
enum Step {
    Planned,
    Done,
    Stuck,
}

async fn keys(engine: &Engine, sql: &'static str) -> laravel::Result<BTreeSet<String>> {
    let rows: Vec<String> = sqlx::query_scalar(sqlx::AssertSqlSafe(sql))
        .fetch_all(engine.pool())
        .await
        .map_err(db)?;
    Ok(rows.into_iter().collect())
}

/// What already exists in this install.
pub async fn existing(engine: &Engine) -> laravel::Result<Existing> {
    let profile = super::profile::load()?;
    let roles: Vec<(String, String)> = sqlx::query_as("SELECT scope, name FROM majan_roles")
        .fetch_all(engine.pool())
        .await
        .map_err(db)?;
    Ok(Existing {
        collections: catalog(engine).await?.into_keys().collect(),
        roles: roles.into_iter().map(|(scope, name)| RoleRef { scope, name }).collect(),
        policies: keys(engine, "SELECT key FROM majan_policies").await?,
        flows: keys(engine, "SELECT key FROM majan_flows").await?,
        endpoints: keys(engine, "SELECT key FROM majan_endpoints").await?,
        dashboards: keys(engine, "SELECT key FROM majan_dashboards").await?,
        plugins: super::plugins::list(engine)
            .await?
            .into_iter()
            .map(|p| (p.plugin.id.clone(), p.plugin))
            .collect(),
        features: profile
            .features
            .iter()
            .filter_map(|f| serde_json::to_value(f).ok().and_then(|v| v.as_str().map(str::to_owned)))
            .collect(),
        locales: super::settings::effective(engine).await?.locales,
    })
}

/// Validates the template and compares it with this install.
pub async fn preview(engine: &Engine, t: &Template) -> laravel::Result<Preview> {
    t.validate().map_err(error::core)?;
    let mut p = t.preview(&existing(engine).await?);
    // Custom endpoint routes must not clash with the ones already served.
    if p.conflicts.is_empty() {
        let mut all = super::endpoints::load_all(engine).await?;
        all.extend(t.endpoints.iter().cloned());
        if let Err(e) = majan_core::endpoint::EndpointRouter::build(all) {
            p.conflicts.push(e.to_string());
        }
    }
    Ok(p)
}

/// What one apply created, so a failure can be undone.
#[derive(Default)]
struct Created {
    collections: Vec<String>,
    plugins: Vec<String>,
    roles: Vec<RoleRef>,
    policies: Vec<String>,
    flows: Vec<String>,
    endpoints: Vec<String>,
    dashboards: Vec<String>,
}

/// True when the panel's home dashboard (`main`) is missing or has no widgets.
async fn main_dashboard_empty(engine: &Engine) -> laravel::Result<bool> {
    let main = engine.dashboard("main").await.map_err(error::port)?;
    Ok(main["widgets"].as_array().is_none_or(Vec::is_empty))
}

/// Applies a template: refused on any conflict or missing part, then the
/// schema in one transaction, then plugins, roles, policies, flows,
/// endpoints and dashboards. A failure after the schema removes what this
/// apply created.
pub async fn apply(engine: &Engine, t: &Template) -> laravel::Result<Value> {
    let p = preview(engine, t).await?;
    if !p.can_apply() {
        return Err(laravel::abort_with(
            409,
            format!(
                "the template cannot be applied: {}",
                p.conflicts
                    .iter()
                    .chain(&p.missing)
                    .cloned()
                    .collect::<Vec<_>>()
                    .join("; ")
            ),
        ));
    }
    let tenant_column = super::profile::load()?.is_multi_tenant();
    // Plan against the catalog read under the schema lock, so a concurrent
    // data-model edit can neither be overwritten nor slip in between.
    engine
        .edit_with(&t.plugins, |cat| t.plan_schema(&engine.dialect, cat, tenant_column))
        .await
        .map_err(edit_error)?;

    let mut created = Created {
        collections: t.collections.iter().map(|c| c.name.to_string()).collect(),
        ..Default::default()
    };
    match write_rest(engine, t, &p, &mut created).await {
        Ok(()) => {
            super::realtime::publish(super::realtime::Event::Schema { collection: None }).await;
            Ok(json!({ "applied": t.id, "version": t.version, "created": p }))
        }
        Err(e) => {
            let undone = undo(engine, &created).await;
            let how = if undone {
                "cleanly"
            } else {
                "partly, see the server log"
            };
            let status = e.status();
            // Server-side failures keep their detail in the log only.
            let reason = if status.is_server_error() {
                tracing::error!(error = %e, template = %t.id, "applying a template failed");
                "an internal error occurred".to_owned()
            } else {
                e.to_string()
            };
            Err(laravel::abort_with(
                status.as_u16(),
                format!("applying the template failed and was undone ({how}): {reason}"),
            ))
        }
    }
}

fn conflict(kind: &str, key: &str) -> laravel::Error {
    laravel::abort_with(
        409,
        format!("{kind} `{key}` was created while the template was being applied"),
    )
}

/// Refuses a key someone created after the preview, so the apply never
/// overwrites it and its undo never removes it. The services below upsert,
/// so this narrows the race to the gap between this check and the write.
async fn not_taken(engine: &Engine, sql: &'static str, kind: &str, key: &str) -> laravel::Result<()> {
    let taken: bool = sqlx::query_scalar(sqlx::AssertSqlSafe(sql))
        .bind(key)
        .fetch_one(engine.pool())
        .await
        .map_err(db)?;
    if taken { Err(conflict(kind, key)) } else { Ok(()) }
}

async fn write_rest(engine: &Engine, t: &Template, p: &Preview, created: &mut Created) -> laravel::Result<()> {
    for plugin in &t.plugins {
        if p.plugins.contains(&plugin.id) {
            not_taken(
                engine,
                "SELECT EXISTS (SELECT 1 FROM majan_plugins WHERE id = $1)",
                "plugin",
                &plugin.id,
            )
            .await?;
            super::plugins::save(engine, plugin).await?;
            created.plugins.push(plugin.id.clone());
        }
    }
    for r in t.roles_in_order().map_err(error::core)? {
        let rr = RoleRef {
            scope: r.scope.clone(),
            name: r.name.clone(),
        };
        if p.roles.contains(&rr) {
            let taken: bool =
                sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM majan_roles WHERE scope = $1 AND name = $2)")
                    .bind(&r.scope)
                    .bind(&r.name)
                    .fetch_one(engine.pool())
                    .await
                    .map_err(db)?;
            if taken {
                return Err(conflict("role", &r.name));
            }
            access::save_role(
                engine,
                &RoleInput {
                    scope: r.scope.clone(),
                    name: r.name.clone(),
                    parent: r.parent.clone(),
                },
            )
            .await?;
            created.roles.push(rr);
        }
    }
    for x in &t.policies {
        let input = PolicyInput {
            policy: x.policy.clone(),
            roles: x
                .roles
                .iter()
                .map(|r| access::RoleRef {
                    scope: r.scope.clone(),
                    name: r.name.clone(),
                })
                .collect(),
        };
        not_taken(
            engine,
            "SELECT EXISTS (SELECT 1 FROM majan_policies WHERE key = $1)",
            "policy",
            &x.policy.id,
        )
        .await?;
        access::save_policy(engine, &input).await?;
        created.policies.push(x.policy.id.clone());
    }
    for f in &t.flows {
        not_taken(
            engine,
            "SELECT EXISTS (SELECT 1 FROM majan_flows WHERE key = $1)",
            "flow",
            &f.id,
        )
        .await?;
        super::flows::save(engine, &f.id, None, f.clone()).await?;
        created.flows.push(f.id.clone());
    }
    for e in &t.endpoints {
        let raw = serde_json::to_value(e).map_err(|e| laravel::Error::msg(e.to_string()))?;
        not_taken(
            engine,
            "SELECT EXISTS (SELECT 1 FROM majan_endpoints WHERE key = $1)",
            "endpoint",
            &e.id,
        )
        .await?;
        super::endpoints::save(engine, &e.id, raw).await?;
        created.endpoints.push(e.id.clone());
    }
    // The panel's home shows the `main` dashboard: while it has no widgets,
    // the template's first dashboard goes there, so it is seen at once.
    let mut home_free = !t.dashboards.contains_key("main") && main_dashboard_empty(engine).await?;
    for (key, widgets) in &t.dashboards {
        let key = if home_free { "main" } else { key.as_str() };
        if !home_free {
            not_taken(
                engine,
                "SELECT EXISTS (SELECT 1 FROM majan_dashboards WHERE key = $1)",
                "dashboard",
                key,
            )
            .await?;
        }
        home_free = false;
        engine
            .save_dashboard(key, &json!({ "widgets": widgets }))
            .await
            .map_err(error::port)?;
        created.dashboards.push(key.to_owned());
    }
    Ok(())
}

/// Best-effort removal of what an apply created; true when all of it went.
async fn undo(engine: &Engine, c: &Created) -> bool {
    let mut ok = true;
    let mut log = |what: &str, r: laravel::Result<()>| {
        if let Err(e) = r {
            ok = false;
            tracing::error!(error = %e, what, "could not undo part of a template apply");
        }
    };
    for k in &c.dashboards {
        log(
            "dashboard",
            sqlx::query("DELETE FROM majan_dashboards WHERE key = $1")
                .bind(k)
                .execute(engine.pool())
                .await
                .map(|_| ())
                .map_err(db),
        );
    }
    for k in &c.endpoints {
        log(
            "endpoint",
            sqlx::query("DELETE FROM majan_endpoints WHERE key = $1")
                .bind(k)
                .execute(engine.pool())
                .await
                .map(|_| ())
                .map_err(db),
        );
    }
    for k in &c.flows {
        log(
            "flow",
            sqlx::query("DELETE FROM majan_flows WHERE key = $1 AND tenant_id IS NULL")
                .bind(k)
                .execute(engine.pool())
                .await
                .map(|_| ())
                .map_err(db),
        );
    }
    for k in &c.policies {
        log("policy", access::delete_policy(engine, k).await);
    }
    for r in &c.roles {
        log("role", access::delete_role(engine, &r.scope, &r.name).await);
    }
    for k in &c.plugins {
        log(
            "plugin",
            sqlx::query("DELETE FROM majan_plugins WHERE id = $1")
                .bind(k)
                .execute(engine.pool())
                .await
                .map(|_| ())
                .map_err(db),
        );
    }
    // Collections last.
    log("collection", drop_collections(engine, &c.collections).await);
    ok
}

/// Drops collections an apply created. A collection is dropped once nothing
/// left points to it; when only cycles remain, one relation field of the
/// cycle is removed first.
async fn drop_collections(engine: &Engine, names: &[String]) -> laravel::Result<()> {
    let tenant_column = super::profile::load()?.is_multi_tenant();
    let mut left: Vec<String> = names.to_vec();
    // Each pass drops a collection or a relation field; bound it all the same.
    for _ in 0..names.len() * 8 + 8 {
        // The choice and the plan are made under the schema lock, against
        // the catalog as it is at that moment.
        let mut step = Step::Planned;
        engine
            .edit(|cat| {
                left.retain(|n| cat.contains_key(n));
                if left.is_empty() {
                    step = Step::Done;
                    return Ok(SchemaPlan::default());
                }
                let pointing = |target: &str| -> Vec<(String, String)> {
                    cat.values()
                        .filter(|o| o.name.as_str() != target)
                        .flat_map(|o| {
                            o.fields
                                .iter()
                                .filter(|f| {
                                    f.relation.as_ref().is_some_and(|r| {
                                        r.related().as_str() == target
                                            && !matches!(r, majan_core::schema::Relation::O2m { .. })
                                    })
                                })
                                .map(move |f| (o.name.to_string(), f.name.to_string()))
                        })
                        .collect()
                };
                let planner = Planner::new(&engine.dialect, cat, tenant_column);
                match left.iter().find(|n| pointing(n).is_empty()) {
                    Some(free) => planner.delete_collection(free),
                    // Break a cycle only through a field of a collection this
                    // apply created; anything else pointing in is not ours.
                    None => match left
                        .iter()
                        .flat_map(|n| pointing(n))
                        .find(|(owner, _)| left.contains(owner))
                    {
                        Some((owner, field)) => planner.delete_field(&owner, &field),
                        None => {
                            step = Step::Stuck;
                            Ok(SchemaPlan::default())
                        }
                    },
                }
            })
            .await
            .map_err(edit_error)?;
        match step {
            Step::Done => return Ok(()),
            Step::Stuck => break,
            Step::Planned => {}
        }
    }
    Err(laravel::Error::msg(format!("could not drop: {}", left.join(", "))))
}

/// The current project as a template. Never includes API keys, webhook
/// secrets, users, tenants, per-user policy attachments or data rows.
pub async fn export(engine: &Engine, id: &str) -> laravel::Result<Template> {
    majan_core::ident::Ident::parse(id).map_err(error::core)?;
    let collections = engine
        .list()
        .await
        .map_err(error::port)?
        .into_iter()
        .filter(|c| !majan_core::schema::is_system_collection(c.name.as_str()))
        .collect();
    let mut roles = Vec::new();
    for scope in ["panel", "app"] {
        for (name, role) in access::load_roles(engine, scope).await? {
            if !DEFAULT_ROLES.contains(&(scope, name.as_str())) {
                roles.push(TemplateRole {
                    scope: scope.into(),
                    name,
                    parent: role.parent,
                });
            }
        }
    }
    let attachments = access::policy_roles(engine).await?;
    let policies = access::load_policies(engine)
        .await?
        .into_values()
        .filter(|p: &Policy| p.id != ADMIN_POLICY)
        .map(|policy| {
            let roles = attachments
                .iter()
                .filter(|(k, _)| *k == policy.id)
                .map(|(_, r)| RoleRef {
                    scope: r.scope.clone(),
                    name: r.name.clone(),
                })
                .collect();
            TemplatePolicy { policy, roles }
        })
        .collect();
    let flows = super::flows::load_for(engine, None)
        .await?
        .into_iter()
        .filter(|r| r.tenant.is_none())
        .map(|r| r.flow)
        .collect();
    let endpoints = super::endpoints::load_all(engine).await?;
    let rows: Vec<(String, sqlx::types::Json<Value>)> =
        sqlx::query_as("SELECT key, definition FROM majan_dashboards ORDER BY key")
            .fetch_all(engine.pool())
            .await
            .map_err(db)?;
    let mut dashboards = BTreeMap::new();
    for (key, def) in rows {
        let widgets = serde_json::from_value(def.0.get("widgets").cloned().unwrap_or(json!([]))).unwrap_or_default();
        dashboards.insert(key, widgets);
    }
    let plugins = super::plugins::list(engine)
        .await?
        .into_iter()
        .map(|p| p.plugin)
        .collect();
    let settings = super::settings::effective(engine).await?;
    Ok(Template {
        format: majan_core::template::FORMAT,
        id: id.to_owned(),
        version: "1.0.0".into(),
        name: BTreeMap::from([("en".into(), settings.project_name)]),
        description: BTreeMap::new(),
        requires: majan_core::template::Requires {
            features: vec![],
            locales: settings.locales,
        },
        collections,
        roles,
        policies,
        flows,
        endpoints,
        dashboards,
        plugins,
    })
}

/// A built-in template by id.
pub fn builtin(id: &str) -> laravel::Result<Template> {
    majan_core::template::builtin()
        .into_iter()
        .find(|t| t.id == id)
        .ok_or_else(|| laravel::abort_with(404, "unknown template"))
}
