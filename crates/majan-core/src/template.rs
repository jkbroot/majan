//! Project templates: a data model with its roles, policies, flows, custom
//! endpoints, dashboards and plugins, applied in one step.
//!
//! The built-in templates live in `crates/majan-core/templates/*.json`; a
//! project can also be exported as a template and applied elsewhere.
//! Applying never changes what exists: any name clash refuses the whole
//! template before the first write. Secrets (API keys, webhook secrets),
//! users and tenants are never part of a template.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::access::Policy;
use crate::ddl::{Catalog, Planner, SchemaPlan};
use crate::dialect::Dialect;
use crate::endpoint::Endpoint;
use crate::error::{CoreError, CoreResult};
use crate::flow::{Flow, Operation};
use crate::ident::Ident;
use crate::plugin::Plugin;
use crate::schema::{Collection, Field, Relation};

/// Template format this server reads and writes.
pub const FORMAT: u32 = 1;

fn format_v1() -> u32 {
    FORMAT
}

/// What a template needs from the install profile.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Requires {
    #[serde(default)]
    pub features: Vec<String>,
    #[serde(default)]
    pub locales: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct RoleRef {
    /// `panel` or `app`.
    pub scope: String,
    pub name: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TemplateRole {
    pub scope: String,
    pub name: String,
    #[serde(default)]
    pub parent: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TemplatePolicy {
    #[serde(flatten)]
    pub policy: Policy,
    /// Roles the policy is attached to.
    #[serde(default)]
    pub roles: Vec<RoleRef>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Template {
    #[serde(default = "format_v1")]
    pub format: u32,
    pub id: String,
    pub version: String,
    #[serde(default)]
    pub name: BTreeMap<String, String>,
    #[serde(default)]
    pub description: BTreeMap<String, String>,
    #[serde(default)]
    pub requires: Requires,
    #[serde(default)]
    pub collections: Vec<Collection>,
    #[serde(default)]
    pub roles: Vec<TemplateRole>,
    #[serde(default)]
    pub policies: Vec<TemplatePolicy>,
    #[serde(default)]
    pub flows: Vec<Flow>,
    #[serde(default)]
    pub endpoints: Vec<Endpoint>,
    /// Dashboard key → widgets.
    #[serde(default)]
    pub dashboards: BTreeMap<String, Vec<crate::dashboard::Widget>>,
    #[serde(default)]
    pub plugins: Vec<Plugin>,
}

/// Names that already exist where the template is applied.
#[derive(Debug, Clone, Default)]
pub struct Existing {
    pub collections: BTreeSet<String>,
    pub roles: BTreeSet<RoleRef>,
    pub policies: BTreeSet<String>,
    pub flows: BTreeSet<String>,
    pub endpoints: BTreeSet<String>,
    pub dashboards: BTreeSet<String>,
    pub plugins: BTreeMap<String, Plugin>,
    pub features: Vec<String>,
    pub locales: Vec<String>,
}

/// What applying would do, shown before anything is written.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct Preview {
    pub collections: Vec<String>,
    pub roles: Vec<RoleRef>,
    pub policies: Vec<String>,
    pub flows: Vec<String>,
    pub endpoints: Vec<String>,
    pub dashboards: Vec<String>,
    pub plugins: Vec<String>,
    /// Names that already exist: the template cannot be applied.
    pub conflicts: Vec<String>,
    /// Features or locales the install lacks: the template cannot be applied.
    pub missing: Vec<String>,
    /// Grants worth a second look (public access, panel or admin access).
    pub warnings: Vec<String>,
}

impl Preview {
    pub fn can_apply(&self) -> bool {
        self.conflicts.is_empty() && self.missing.is_empty()
    }
}

fn bad<T>(m: String) -> CoreResult<T> {
    Err(CoreError::InvalidConfig(m))
}

/// Features a template part needs.
const FLOW_FEATURE: &str = "flows";
const DASHBOARD_FEATURE: &str = "dashboards";

impl Template {
    /// Checks the template on its own (no database needed).
    pub fn validate(&self) -> CoreResult<()> {
        if self.format != FORMAT {
            return bad(format!(
                "template format {} is not supported (this server reads format {FORMAT})",
                self.format
            ));
        }
        Ident::parse(&self.id)?;
        if !crate::plugin::valid_version(&self.version) {
            return bad(format!(
                "template version `{}` must look like 1.2.3",
                self.version
            ));
        }
        let mut names = BTreeSet::new();
        for c in &self.collections {
            Ident::parse_user(c.name.as_str())?;
            if !names.insert(c.name.to_string()) {
                return bad(format!("collection `{}` appears twice", c.name));
            }
            c.validate()?;
        }
        let mut roles = BTreeSet::new();
        for r in &self.roles {
            if !matches!(r.scope.as_str(), "panel" | "app") {
                return bad(format!("role `{}`: scope must be panel or app", r.name));
            }
            Ident::parse(&r.name)?;
            if let Some(p) = &r.parent {
                Ident::parse(p)?;
            }
            if !roles.insert((r.scope.clone(), r.name.clone())) {
                return bad(format!("role `{}` ({}) appears twice", r.name, r.scope));
            }
        }
        self.roles_in_order()?;
        let mut keys = BTreeSet::new();
        for p in &self.policies {
            Ident::parse(&p.policy.id)?;
            if !keys.insert(p.policy.id.clone()) {
                return bad(format!("policy `{}` appears twice", p.policy.id));
            }
            p.policy.validate()?;
            for r in &p.roles {
                if !matches!(r.scope.as_str(), "panel" | "app") {
                    return bad(format!(
                        "policy `{}`: role scope must be panel or app",
                        p.policy.id
                    ));
                }
                Ident::parse(&r.name)?;
            }
        }
        let mut plugin_ids = BTreeSet::new();
        for p in &self.plugins {
            if !plugin_ids.insert(p.id.as_str()) {
                return bad(format!("plugin `{}` appears twice", p.id));
            }
            p.validate()?;
        }
        let mut flow_ids = BTreeSet::new();
        for f in &self.flows {
            Ident::parse(&f.id)?;
            if !flow_ids.insert(f.id.clone()) {
                return bad(format!("flow `{}` appears twice", f.id));
            }
            f.validate()?;
        }
        let mut endpoint_ids = BTreeSet::new();
        for e in &self.endpoints {
            Ident::parse(&e.id)?;
            if !endpoint_ids.insert(e.id.clone()) {
                return bad(format!("endpoint `{}` appears twice", e.id));
            }
            e.validate()?;
        }
        crate::endpoint::EndpointRouter::build(self.endpoints.clone())?;
        for (key, widgets) in &self.dashboards {
            Ident::parse(key)?;
            for w in widgets {
                w.validate_layout()?;
            }
        }
        // Plugins used here must ship with the template or be installed
        // already: checked against the install in `preview`.
        Ok(())
    }

    /// Plugin ids referenced by flow steps, endpoints and panel extensions
    /// the collections use (`ext:` interfaces, extension layouts).
    pub fn plugin_references(&self) -> BTreeSet<String> {
        let mut out = BTreeSet::new();
        for c in &self.collections {
            out.extend(crate::panel_ext::plugins_used(c));
        }
        for f in &self.flows {
            for node in f.nodes.values() {
                if let Operation::Plugin { plugin, .. } = &node.operation {
                    out.insert(plugin.clone());
                }
            }
        }
        for e in &self.endpoints {
            if let crate::endpoint::Handler::Plugin { plugin, .. } = &e.handler {
                out.insert(plugin.clone());
            }
        }
        out
    }

    /// The template's roles with every parent before its children, so they
    /// can be saved one by one. Refuses a parent cycle.
    pub fn roles_in_order(&self) -> CoreResult<Vec<&TemplateRole>> {
        let in_template = |scope: &str, name: &str| {
            self.roles
                .iter()
                .any(|r| r.scope == scope && r.name == name)
        };
        let mut placed: BTreeSet<(&str, &str)> = BTreeSet::new();
        let mut out = Vec::with_capacity(self.roles.len());
        while out.len() < self.roles.len() {
            let before = out.len();
            for r in &self.roles {
                if placed.contains(&(r.scope.as_str(), r.name.as_str())) {
                    continue;
                }
                let ready = match &r.parent {
                    Some(p) if in_template(&r.scope, p) => {
                        placed.contains(&(r.scope.as_str(), p.as_str()))
                    }
                    _ => true,
                };
                if ready {
                    placed.insert((r.scope.as_str(), r.name.as_str()));
                    out.push(r);
                }
            }
            if out.len() == before {
                return bad("template roles have a parent cycle".into());
            }
        }
        Ok(out)
    }

    /// What applying would create, what clashes and what is missing.
    pub fn preview(&self, existing: &Existing) -> Preview {
        let mut p = Preview::default();
        let mut clash =
            |kind: &str, name: &str| p.conflicts.push(format!("{kind} `{name}` already exists"));
        for c in &self.collections {
            if existing.collections.contains(c.name.as_str()) {
                clash("collection", c.name.as_str());
            }
        }
        for x in &self.policies {
            if existing.policies.contains(&x.policy.id) {
                clash("policy", &x.policy.id);
            }
        }
        for f in &self.flows {
            if existing.flows.contains(&f.id) {
                clash("flow", &f.id);
            }
        }
        for e in &self.endpoints {
            if existing.endpoints.contains(&e.id) {
                clash("endpoint", &e.id);
            }
        }
        for key in self.dashboards.keys() {
            if existing.dashboards.contains(key) {
                clash("dashboard", key);
            }
        }
        for plugin in &self.plugins {
            match existing.plugins.get(&plugin.id) {
                // The same plugin, already installed: nothing to do.
                Some(installed) if installed == plugin => {}
                Some(_) => clash("a different version of plugin", &plugin.id),
                None => p.plugins.push(plugin.id.clone()),
            }
        }
        for id in self.plugin_references() {
            if !self.plugins.iter().any(|x| x.id == id) && !existing.plugins.contains_key(&id) {
                p.missing.push(format!("plugin `{id}`"));
            }
        }

        let mut needs: BTreeSet<String> = self.requires.features.iter().cloned().collect();
        if !self.flows.is_empty() {
            needs.insert(FLOW_FEATURE.into());
        }
        if !self.dashboards.is_empty() {
            needs.insert(DASHBOARD_FEATURE.into());
        }
        for f in needs {
            if !existing.features.contains(&f) {
                p.missing.push(format!("feature `{f}`"));
            }
        }
        for l in &self.requires.locales {
            if !existing.locales.contains(l) {
                p.missing.push(format!("locale `{l}`"));
            }
        }

        p.collections = self
            .collections
            .iter()
            .map(|c| c.name.to_string())
            .collect();
        p.roles = self
            .roles
            .iter()
            .map(|r| RoleRef {
                scope: r.scope.clone(),
                name: r.name.clone(),
            })
            .filter(|r| !existing.roles.contains(r))
            .collect();
        for r in &self.roles {
            if let Some(parent) = &r.parent {
                let parent_ref = RoleRef {
                    scope: r.scope.clone(),
                    name: parent.clone(),
                };
                let known = existing.roles.contains(&parent_ref)
                    || self
                        .roles
                        .iter()
                        .any(|t| t.scope == r.scope && &t.name == parent);
                if !known {
                    p.missing.push(format!("role `{parent}` ({})", r.scope));
                }
            }
        }
        for x in &self.policies {
            for r in &x.roles {
                let known = existing.roles.contains(r)
                    || self
                        .roles
                        .iter()
                        .any(|t| t.scope == r.scope && t.name == r.name);
                if !known {
                    p.missing.push(format!("role `{}` ({})", r.name, r.scope));
                }
            }
        }
        p.policies = self.policies.iter().map(|x| x.policy.id.clone()).collect();
        p.flows = self.flows.iter().map(|f| f.id.clone()).collect();
        p.endpoints = self.endpoints.iter().map(|e| e.id.clone()).collect();
        p.dashboards = self.dashboards.keys().cloned().collect();
        p.warnings = self.warnings();
        p.missing.sort();
        p.missing.dedup();
        p
    }

    /// Grants and settings an admin should look at before applying.
    pub fn warnings(&self) -> Vec<String> {
        let mut out = Vec::new();
        for x in &self.policies {
            let id = &x.policy.id;
            if x.policy.admin_access {
                out.push(format!("policy `{id}` grants full admin access"));
            }
            if x.policy.panel_access {
                out.push(format!("policy `{id}` allows signing in to the panel"));
            }
            if x.roles
                .iter()
                .any(|r| r.scope == "app" && r.name == "public")
            {
                for rule in &x.policy.rules {
                    out.push(format!(
                        "policy `{id}`: anyone, signed in or not, may {} `{}`",
                        serde_json::to_value(rule.action)
                            .ok()
                            .and_then(|v| v.as_str().map(str::to_owned))
                            .unwrap_or_default(),
                        rule.collection
                    ));
                }
            }
        }
        for e in &self.endpoints {
            if matches!(e.auth, crate::endpoint::EndpointAuth::Public) {
                out.push(format!("endpoint `{}` ({}) is public", e.id, e.path));
            }
        }
        for f in &self.flows {
            for (id, node) in &f.nodes {
                if let Operation::Request { url, headers, .. } = &node.operation {
                    out.push(format!("flow `{}` step `{id}` calls {url}", f.id));
                    if !headers.is_empty() {
                        out.push(format!(
                            "flow `{}` step `{id}` sends headers written in the template",
                            f.id
                        ));
                    }
                }
            }
        }
        out
    }

    /// One schema plan that creates every collection of the template, for
    /// one transaction. Collections are created in dependency order;
    /// relations to collections that do not exist yet (cycles, aliases) are
    /// added afterwards, and reverse aliases are left to the field that
    /// declares them.
    pub fn plan_schema(
        &self,
        dialect: &dyn Dialect,
        catalog: &Catalog,
        tenant_column: bool,
    ) -> CoreResult<SchemaPlan> {
        plan_schema(dialect, catalog, tenant_column, &self.collections)
    }
}

/// Aliases created by another field's `reverse` (regenerated, never copied).
fn generated_aliases(collections: &[Collection]) -> BTreeSet<(String, String)> {
    let mut out = BTreeSet::new();
    for c in collections {
        for f in &c.fields {
            match &f.relation {
                Some(Relation::M2o {
                    collection,
                    reverse: Some(rev),
                    ..
                })
                | Some(Relation::M2m {
                    collection,
                    reverse: Some(rev),
                    ..
                }) => {
                    out.insert((collection.to_string(), rev.to_string()));
                }
                _ => {}
            }
        }
    }
    out
}

/// Order in which deferred fields are added: columns, then m2m, then o2m
/// (an o2m needs the m2o it mirrors).
fn defer_rank(f: &Field) -> u8 {
    match &f.relation {
        Some(Relation::M2o { .. }) => 0,
        Some(Relation::M2m { .. }) => 1,
        _ => 2,
    }
}

pub fn plan_schema(
    dialect: &dyn Dialect,
    catalog: &Catalog,
    tenant_column: bool,
    collections: &[Collection],
) -> CoreResult<SchemaPlan> {
    let generated = generated_aliases(collections);
    let mut pending: Vec<Collection> = collections
        .iter()
        .cloned()
        .map(|mut c| {
            let owner = c.name.to_string();
            c.fields
                .retain(|f| !generated.contains(&(owner.clone(), f.name.to_string())));
            c
        })
        .collect();
    let mut cat = catalog.clone();
    let mut out = SchemaPlan::default();
    let mut touched: Vec<String> = Vec::new();
    let mut deferred: Vec<(String, Field)> = Vec::new();

    let absorb =
        |cat: &mut Catalog, plan: SchemaPlan, out: &mut SchemaPlan, touched: &mut Vec<String>| {
            out.ddl.extend(plan.ddl);
            for c in plan.upsert {
                if !touched.contains(&c.name.to_string()) {
                    touched.push(c.name.to_string());
                }
                cat.insert(c.name.to_string(), c);
            }
        };

    while !pending.is_empty() {
        // A collection whose m2o targets all exist (or point at itself).
        let ready = pending.iter().position(|c| {
            c.fields.iter().all(|f| match &f.relation {
                Some(Relation::M2o { collection, .. }) => {
                    collection == &c.name || cat.contains_key(collection.as_str())
                }
                _ => true,
            })
        });
        // A cycle: start with the first one and add its open m2o fields later.
        let index = ready.unwrap_or(0);
        let mut c = pending.remove(index);
        let owner = c.name.to_string();
        let mut keep = Vec::new();
        for f in std::mem::take(&mut c.fields) {
            let waits = match &f.relation {
                Some(r) => {
                    let target = r.related().as_str();
                    target != owner && !cat.contains_key(target)
                        || matches!(r, Relation::O2m { .. }) && target != owner
                }
                None => false,
            };
            if waits {
                if matches!(f.relation, Some(Relation::M2o { .. }))
                    && !f.nullable
                    && f.default.is_none()
                {
                    return bad(format!(
                        "`{owner}.{}` closes a cycle of relations, so it must be nullable",
                        f.name
                    ));
                }
                deferred.push((owner.clone(), f));
            } else {
                keep.push(f);
            }
        }
        c.fields = keep;
        let plan = Planner::new(dialect, &cat, tenant_column).create_collection(c)?;
        absorb(&mut cat, plan, &mut out, &mut touched);
    }

    deferred.sort_by_key(|(_, f)| defer_rank(f));
    for (owner, f) in deferred {
        let plan = Planner::new(dialect, &cat, tenant_column).add_field(&owner, f)?;
        absorb(&mut cat, plan, &mut out, &mut touched);
    }
    out.upsert = touched.iter().filter_map(|n| cat.get(n).cloned()).collect();
    Ok(out)
}

/// The templates shipped with Majan.
pub fn builtin() -> Vec<Template> {
    [
        include_str!("../templates/store.json"),
        include_str!("../templates/content.json"),
        include_str!("../templates/bookings.json"),
    ]
    .iter()
    .map(|s| serde_json::from_str(s).expect("built-in templates are valid JSON"))
    .collect()
}

/// A short description of a template for listings.
pub fn summary(t: &Template) -> Value {
    serde_json::json!({
        "id": t.id,
        "version": t.version,
        "name": t.name,
        "description": t.description,
        "requires": t.requires,
        "counts": {
            "collections": t.collections.len(),
            "policies": t.policies.len(),
            "flows": t.flows.len(),
            "endpoints": t.endpoints.len(),
            "dashboards": t.dashboards.len(),
            "plugins": t.plugins.len(),
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dialect::Postgres;
    use serde_json::json;

    fn files_catalog() -> Catalog {
        let mut c = Catalog::new();
        c.insert(
            crate::schema::FILES.into(),
            crate::schema::files_collection(),
        );
        c
    }

    fn all_features() -> Existing {
        Existing {
            features: [
                "app_auth",
                "files",
                "flows",
                "dashboards",
                "realtime",
                "audit",
                "mcp",
            ]
            .map(String::from)
            .to_vec(),
            locales: vec!["ar".into(), "en".into()],
            // The roles every install starts with.
            roles: [("panel", "admin"), ("app", "customer"), ("app", "public")]
                .map(|(scope, name)| RoleRef {
                    scope: scope.into(),
                    name: name.into(),
                })
                .into(),
            ..Default::default()
        }
    }

    #[test]
    fn builtin_templates_validate_preview_and_plan() {
        let templates = builtin();
        assert_eq!(templates.len(), 3);
        for t in templates {
            t.validate().unwrap_or_else(|e| panic!("{}: {e}", t.id));
            let preview = t.preview(&all_features());
            assert!(preview.can_apply(), "{}: {preview:?}", t.id);
            for tenant in [false, true] {
                let plan = t
                    .plan_schema(&Postgres, &files_catalog(), tenant)
                    .unwrap_or_else(|e| panic!("{} (tenant {tenant}): {e}", t.id));
                for c in &t.collections {
                    let stored = plan
                        .upsert
                        .iter()
                        .find(|u| u.name == c.name)
                        .unwrap_or_else(|| panic!("{} planned", c.name));
                    for f in &c.fields {
                        assert!(
                            stored.find_field(f.name.as_str()).is_some(),
                            "{}.{} planned",
                            c.name,
                            f.name
                        );
                    }
                }
                assert!(
                    plan.ddl
                        .iter()
                        .filter(|s| s.starts_with("CREATE TABLE"))
                        .count()
                        >= t.collections.len()
                );
            }
        }
    }

    fn two_way() -> Vec<Collection> {
        serde_json::from_value(json!([
            {"name": "authors", "fields": [
                {"name": "name", "type": "string"},
                {"name": "books", "type": "alias", "relation": {"kind": "o2m", "collection": "books", "field": "writer"}},
                {"name": "favorite", "type": "big_integer", "nullable": true, "relation": {"kind": "m2o", "collection": "books"}}
            ]},
            {"name": "tags", "fields": [{"name": "label", "type": "string"}]},
            {"name": "books", "fields": [
                {"name": "title", "type": "string"},
                {"name": "writer", "type": "big_integer", "nullable": true, "relation": {"kind": "m2o", "collection": "authors", "reverse": "books"}},
                {"name": "topics", "type": "alias", "relation": {"kind": "m2m", "collection": "tags", "reverse": "books"}}
            ]}
        ]))
        .unwrap()
    }

    #[test]
    fn cycles_and_reverse_aliases_are_planned_once() {
        let plan = plan_schema(&Postgres, &files_catalog(), false, &two_way()).unwrap();
        let get = |n: &str| plan.upsert.iter().find(|c| c.name.as_str() == n).unwrap();
        // Reverse aliases come from the declaring field, exactly once.
        assert_eq!(
            get("authors")
                .fields
                .iter()
                .filter(|f| f.name.as_str() == "books")
                .count(),
            1
        );
        assert_eq!(
            get("tags")
                .fields
                .iter()
                .filter(|f| f.name.as_str() == "books")
                .count(),
            1
        );
        assert!(get("authors").find_field("favorite").is_some());
        let junctions = plan
            .ddl
            .iter()
            .filter(|s| s.starts_with("CREATE TABLE \"book_tag\""))
            .count();
        assert_eq!(junctions, 1, "{:#?}", plan.ddl);
    }

    #[test]
    fn a_required_relation_cannot_close_a_cycle() {
        let mut cs = two_way();
        for f in cs[0].fields.iter_mut() {
            if f.name.as_str() == "favorite" {
                f.nullable = false;
            }
        }
        // books -> authors is satisfiable first only if authors exists; authors
        // needs books for `favorite`: a required cycle.
        for f in cs[2].fields.iter_mut() {
            if f.name.as_str() == "writer" {
                f.nullable = false;
            }
        }
        let err = plan_schema(&Postgres, &files_catalog(), false, &cs).unwrap_err();
        assert!(err.to_string().contains("cycle"), "{err}");
    }

    #[test]
    fn preview_reports_conflicts_missing_parts_and_risky_grants() {
        let t = builtin().into_iter().find(|t| t.id == "store").unwrap();
        let mut ex = Existing {
            collections: ["products".to_string()].into(),
            ..Default::default()
        };
        ex.locales = vec!["ar".into()];
        let p = t.preview(&ex);
        assert!(!p.can_apply());
        assert!(p.conflicts.iter().any(|c| c.contains("products")), "{p:?}");
        assert!(p.missing.iter().any(|m| m.contains("flows")), "{p:?}");
        assert!(p.warnings.iter().any(|w| w.contains("anyone")), "{p:?}");
    }

    #[test]
    fn panel_extension_references_need_their_plugin() {
        let mut t = builtin().into_iter().find(|t| t.id == "store").unwrap();
        t.collections[0].fields[0].meta.interface = Some("ext:demo.stars".into());
        let ex = Existing {
            locales: vec!["ar".into(), "en".into()],
            features: vec!["flows".into(), "dashboards".into()],
            ..Default::default()
        };
        assert!(t.plugin_references().contains("demo"));
        assert!(t.preview(&ex).missing.iter().any(|m| m.contains("`demo`")));
        // Shipped with the template, it is not missing; the reference is carried as is.
        t.plugins.push(
            serde_json::from_value(serde_json::json!({
                "id": "demo", "version": "1.0.0",
                "panel": {"interfaces": {"stars": {"label": {"en": "Stars"}, "types": ["string"], "source": "x"}}}
            }))
            .unwrap(),
        );
        assert!(!t.preview(&ex).missing.iter().any(|m| m.contains("`demo`")));
        let back: Template = serde_json::from_value(serde_json::to_value(&t).unwrap()).unwrap();
        assert_eq!(back.collections[0].fields[0].meta.interface.as_deref(), Some("ext:demo.stars"));
    }

    fn role(scope: &str, name: &str, parent: Option<&str>) -> TemplateRole {
        TemplateRole {
            scope: scope.into(),
            name: name.into(),
            parent: parent.map(Into::into),
        }
    }

    #[test]
    fn roles_are_ordered_parents_first() {
        let mut t = builtin().remove(0);
        t.roles = vec![
            role("app", "editor", Some("author")),
            role("app", "author", Some("reader")),
            role("app", "reader", None),
            role("panel", "author", None),
            role("app", "guest", Some("public")),
        ];
        t.validate().unwrap();
        let names: Vec<_> = t
            .roles_in_order()
            .unwrap()
            .iter()
            .map(|r| format!("{}.{}", r.scope, r.name))
            .collect();
        let at = |n: &str| names.iter().position(|x| x == n).unwrap();
        assert!(at("app.reader") < at("app.author"));
        assert!(at("app.author") < at("app.editor"));

        t.roles = vec![role("app", "a", Some("b")), role("app", "b", Some("a"))];
        assert!(t.validate().is_err(), "cycle");
        t.roles = vec![role("app", "a", None), role("app", "a", None)];
        assert!(t.validate().is_err(), "duplicate");
    }

    #[test]
    fn preview_reports_a_missing_parent_role() {
        let mut t = builtin().remove(0);
        t.roles = vec![
            role("app", "editor", Some("nobody")),
            role("app", "guest", Some("public")),
        ];
        let ex = Existing {
            roles: [RoleRef {
                scope: "app".into(),
                name: "public".into(),
            }]
            .into(),
            ..Default::default()
        };
        let p = t.preview(&ex);
        assert!(p.missing.iter().any(|m| m.contains("nobody")), "{p:?}");
        assert!(!p.missing.iter().any(|m| m.contains("`public`")), "{p:?}");
    }

    #[test]
    fn rejects_unknown_format_and_duplicates() {
        let mut t = builtin().remove(0);
        t.format = 9;
        assert!(t.validate().is_err());
        let mut t = builtin().remove(0);
        let c = t.collections[0].clone();
        t.collections.push(c);
        assert!(t.validate().is_err());
    }
}
