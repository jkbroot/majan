//! Moving a data model between installs (development → staging →
//! production): a snapshot of the collections, a diff against the install it
//! is applied to, and one schema plan that brings that install to the
//! snapshot, applied in one transaction.
//!
//! Rules:
//! - Field types and relations never change in place (that would corrupt
//!   data); such differences are conflicts and nothing is applied.
//! - Dropping collections and fields that the snapshot lacks happens only
//!   when the caller allows it; otherwise they are reported and kept.
//! - A diff carries the hash of the catalog it was computed against, so an
//!   apply can refuse a catalog that changed in between.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::ddl::{Catalog, CollectionPatch, FieldPatch, Planner, SchemaPlan};
use crate::dialect::Dialect;
use crate::error::{CoreError, CoreResult};
use crate::ident::Ident;
use crate::schema::{Collection, Field, Relation};

/// Format version of snapshot files.
pub const VERSION: u32 = 1;
pub const MAX_COLLECTIONS: usize = 1000;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Snapshot {
    pub majan: u32,
    /// Hash of the collections, for comparing installs at a glance.
    #[serde(default)]
    pub hash: String,
    pub collections: Vec<Collection>,
    /// Adopted tables of the source install that collections may point at.
    /// They are not part of the snapshot: the target adopts its own.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub adopted: Vec<String>,
}

/// User collections only (system ones such as `majan_files` are built in).
/// Adopted tables are left out: each install adopts its own database.
fn user(c: &Collection) -> bool {
    !c.name.as_str().starts_with("majan_") && !c.is_adopted()
}

/// A user collection as it is exported: field positions renumbered from 0,
/// so two installs with the same field order compare equal.
fn normalized(c: &Collection) -> Collection {
    let mut c = c.clone();
    for (i, f) in c.fields.iter_mut().enumerate() {
        f.meta.sort = i as i32;
    }
    c
}

/// A stable hash of the user collections, independent of their order.
pub fn hash(catalog: &Catalog) -> String {
    let user: Vec<Collection> = catalog.values().filter(|c| user(c)).map(normalized).collect();
    let bytes = serde_json::to_vec(&user).unwrap_or_default();
    let digest = Sha256::digest(&bytes);
    digest.iter().take(16).map(|b| format!("{b:02x}")).collect()
}

pub fn take(catalog: &Catalog) -> Snapshot {
    Snapshot {
        majan: VERSION,
        hash: hash(catalog),
        collections: catalog.values().filter(|c| user(c)).map(normalized).collect(),
        adopted: catalog
            .values()
            .filter(|c| c.is_adopted())
            .map(|c| c.name.to_string())
            .collect(),
    }
}

fn bad<T>(msg: impl Into<String>) -> CoreResult<T> {
    Err(CoreError::InvalidConfig(format!("snapshot: {}", msg.into())))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Action {
    CreateCollection,
    UpdateCollection,
    DeleteCollection,
    AddField,
    UpdateField,
    DeleteField,
    ReorderFields,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Change {
    pub action: Action,
    pub collection: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub field: Option<String>,
    /// Destructive changes lose data; they need `allow_delete`.
    pub destructive: bool,
    /// Set when the change was left out (a delete that was not allowed).
    pub skipped: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Conflict {
    pub collection: String,
    pub field: String,
    pub reason: String,
}

#[derive(Debug, Default, Serialize)]
pub struct Diff {
    /// Hash of the catalog the diff was computed against.
    pub hash: String,
    pub changes: Vec<Change>,
    pub conflicts: Vec<Conflict>,
    #[serde(skip)]
    pub plan: SchemaPlan,
}

impl Diff {
    pub fn is_empty(&self) -> bool {
        self.changes.iter().all(|c| c.skipped) && self.conflicts.is_empty()
    }
}

/// Checks a snapshot on its own: version, names, duplicates, limits.
pub fn check(s: &Snapshot) -> CoreResult<()> {
    if s.majan != VERSION {
        return bad(format!("format {} is not supported (expected {VERSION})", s.majan));
    }
    if s.collections.len() > MAX_COLLECTIONS {
        return bad(format!("at most {MAX_COLLECTIONS} collections"));
    }
    let mut seen = BTreeSet::new();
    for c in &s.collections {
        Ident::parse_user(c.name.as_str())?;
        if !seen.insert(c.name.as_str()) {
            return bad(format!("collection `{}` is listed twice", c.name));
        }
        c.validate()?;
    }
    for c in &s.collections {
        for f in &c.fields {
            if let Some(r) = &f.relation {
                let target = r.related().as_str();
                // System collections (files) exist in every install.
                if !seen.contains(target)
                    && !target.starts_with("majan_")
                    && !s.adopted.iter().any(|a| a == target)
                {
                    return bad(format!(
                        "`{}.{}` points at `{target}`, which the snapshot lacks",
                        c.name, f.name
                    ));
                }
            }
        }
    }
    Ok(())
}

/// Plans and the catalog they lead to, merged step by step.
struct Builder<'a> {
    dialect: &'a dyn Dialect,
    tenant_column: bool,
    cat: Catalog,
    out: SchemaPlan,
    upserts: BTreeMap<String, Collection>,
    deletes: BTreeSet<String>,
}

impl<'a> Builder<'a> {
    fn planner(&self) -> Planner<'_> {
        Planner::new(self.dialect, &self.cat, self.tenant_column)
    }

    fn absorb(&mut self, plan: SchemaPlan) {
        self.out.ddl.extend(plan.ddl);
        self.out.renamed_fields.extend(plan.renamed_fields);
        for c in plan.upsert {
            self.deletes.remove(c.name.as_str());
            self.upserts.insert(c.name.to_string(), c.clone());
            self.cat.insert(c.name.to_string(), c);
        }
        for name in plan.delete {
            self.upserts.remove(&name);
            self.cat.remove(&name);
            self.deletes.insert(name);
        }
    }

    fn finish(mut self) -> SchemaPlan {
        self.out.upsert = self.upserts.into_values().collect();
        self.out.delete = self.deletes.into_iter().collect();
        self.out
    }
}

/// Order of added fields: columns and m2o first, then m2m, then o2m (an o2m
/// needs the m2o it mirrors, which may create it as a reverse alias).
fn add_rank(f: &Field) -> u8 {
    match &f.relation {
        None | Some(Relation::M2o { .. }) => 0,
        Some(Relation::M2m { .. }) => 1,
        _ => 2,
    }
}

fn patch_of(f: &Field) -> FieldPatch {
    FieldPatch {
        meta: Some(f.meta.clone()),
        rules: Some(f.rules.clone()),
        nullable: Some(f.nullable),
        unique: Some(f.unique),
        default: Some(f.default.clone()),
        translations: Some(f.translations.clone()),
    }
}

/// Fields compared without their position, which reordering handles.
fn same_settings(a: &Field, b: &Field) -> bool {
    let mut a = a.clone();
    a.meta.sort = b.meta.sort;
    &a == b
}

fn points_at(f: &Field, target: &str) -> bool {
    f.relation
        .as_ref()
        .is_some_and(|r| r.related().as_str() == target && !matches!(r, Relation::O2m { .. }))
}

/// Computes the changes that bring `current` to `target`, and the plan for
/// them. Conflicts leave the plan empty.
pub fn diff(
    dialect: &dyn Dialect,
    current: &Catalog,
    target: &Snapshot,
    tenant_column: bool,
    allow_delete: bool,
) -> CoreResult<Diff> {
    check(target)?;
    let mut d = Diff {
        hash: hash(current),
        ..Default::default()
    };
    let wanted: BTreeMap<&str, &Collection> = target.collections.iter().map(|c| (c.name.as_str(), c)).collect();
    let change = |action, collection: &str, field: Option<&str>, destructive, skipped| Change {
        action,
        collection: collection.to_owned(),
        field: field.map(str::to_owned),
        destructive,
        skipped,
    };

    // Adopted tables are each install's own: they must be there, and a
    // snapshot collection may not take their place.
    for name in &target.adopted {
        if !current.get(name).is_some_and(Collection::is_adopted) {
            d.conflicts.push(Conflict {
                collection: name.clone(),
                field: String::new(),
                reason: "adopt this table on this install first".into(),
            });
        }
    }
    for name in wanted.keys() {
        if current.get(*name).is_some_and(Collection::is_adopted) {
            d.conflicts.push(Conflict {
                collection: name.to_string(),
                field: String::new(),
                reason: "an adopted table has this name here".into(),
            });
        }
    }

    // Conflicts first: nothing is planned when a type or relation differs.
    for (name, t) in &wanted {
        let Some(c) = current.get(*name) else { continue };
        if c.soft_delete != t.soft_delete {
            d.conflicts.push(Conflict {
                collection: name.to_string(),
                field: String::new(),
                reason: "soft delete differs; it cannot be changed on an existing collection".into(),
            });
        }
        for tf in &t.fields {
            let Some(cf) = c.find_field(tf.name.as_str()) else {
                continue;
            };
            if cf.kind != tf.kind {
                d.conflicts.push(Conflict {
                    collection: name.to_string(),
                    field: tf.name.to_string(),
                    reason: format!("type differs ({:?} here, {:?} in the snapshot)", cf.kind, tf.kind),
                });
            } else if cf.relation != tf.relation {
                d.conflicts.push(Conflict {
                    collection: name.to_string(),
                    field: tf.name.to_string(),
                    reason: "relation differs".into(),
                });
            }
        }
    }
    if !d.conflicts.is_empty() {
        return Ok(d);
    }

    let mut b = Builder {
        dialect,
        tenant_column,
        cat: current.clone(),
        out: SchemaPlan::default(),
        upserts: BTreeMap::new(),
        deletes: BTreeSet::new(),
    };

    // 1. New collections, in dependency order (as templates do).
    let new: Vec<Collection> = target
        .collections
        .iter()
        .filter(|c| !current.contains_key(c.name.as_str()))
        .cloned()
        .collect();
    if !new.is_empty() {
        let plan = crate::template::plan_schema(dialect, &b.cat, tenant_column, &new)?;
        b.absorb(plan);
        for c in &new {
            d.changes
                .push(change(Action::CreateCollection, c.name.as_str(), None, false, false));
        }
    }

    // 2. Fields the snapshot adds to existing collections. A reverse alias
    // created by an earlier field is no longer missing when its turn comes.
    let mut adds: Vec<(&str, &Field)> = Vec::new();
    for t in &target.collections {
        if new.iter().any(|n| n.name == t.name) {
            continue;
        }
        for f in &t.fields {
            if current
                .get(t.name.as_str())
                .and_then(|c| c.find_field(f.name.as_str()))
                .is_none()
            {
                adds.push((t.name.as_str(), f));
            }
        }
    }
    adds.sort_by_key(|(_, f)| add_rank(f));
    for (c, f) in adds {
        let exists = b.cat.get(c).and_then(|x| x.find_field(f.name.as_str())).is_some();
        if !exists {
            let plan = b.planner().add_field(c, f.clone())?;
            b.absorb(plan);
        }
        d.changes
            .push(change(Action::AddField, c, Some(f.name.as_str()), false, false));
    }

    // 3. Settings of fields and collections both sides have.
    for t in &target.collections {
        let Some(c) = current.get(t.name.as_str()) else {
            continue;
        };
        for tf in &t.fields {
            let Some(cf) = c.find_field(tf.name.as_str()) else {
                continue;
            };
            if !same_settings(cf, tf) {
                let plan = b
                    .planner()
                    .update_field(t.name.as_str(), tf.name.as_str(), patch_of(tf))?;
                b.absorb(plan);
                d.changes.push(change(
                    Action::UpdateField,
                    t.name.as_str(),
                    Some(tf.name.as_str()),
                    false,
                    false,
                ));
            }
        }
        if c.labels != t.labels || c.icon != t.icon || c.meta != t.meta {
            let patch = CollectionPatch {
                labels: Some(t.labels.clone()),
                icon: Some(t.icon.clone()),
                meta: None,
            };
            b.absorb(b.planner().update_collection(t.name.as_str(), patch)?);
            d.changes
                .push(change(Action::UpdateCollection, t.name.as_str(), None, false, false));
        }
    }

    // 4. Fields the snapshot drops from collections it keeps.
    for t in &target.collections {
        let Some(c) = current.get(t.name.as_str()) else {
            continue;
        };
        for cf in &c.fields {
            if t.find_field(cf.name.as_str()).is_some() {
                continue;
            }
            if allow_delete {
                // An alias may already be gone with the field it mirrored.
                if b.cat
                    .get(t.name.as_str())
                    .and_then(|x| x.find_field(cf.name.as_str()))
                    .is_some()
                {
                    let plan = b.planner().delete_field(t.name.as_str(), cf.name.as_str())?;
                    b.absorb(plan);
                }
            }
            d.changes.push(change(
                Action::DeleteField,
                t.name.as_str(),
                Some(cf.name.as_str()),
                !cf.is_alias(),
                !allow_delete,
            ));
        }
    }

    // 5. Collections the snapshot lacks: those nothing points at go first;
    // a cycle is broken through one of its own fields.
    let mut gone: Vec<String> = current
        .values()
        .filter(|c| user(c) && !wanted.contains_key(c.name.as_str()))
        .map(|c| c.name.to_string())
        .collect();
    for name in &gone {
        d.changes
            .push(change(Action::DeleteCollection, name, None, true, !allow_delete));
    }
    while allow_delete && !gone.is_empty() {
        let pointing = |cat: &Catalog, target: &str| -> Option<(String, String)> {
            cat.values().filter(|o| o.name.as_str() != target).find_map(|o| {
                o.fields
                    .iter()
                    .find(|f| points_at(f, target))
                    .map(|f| (o.name.to_string(), f.name.to_string()))
            })
        };
        if let Some(i) = gone.iter().position(|n| pointing(&b.cat, n).is_none()) {
            let name = gone.remove(i);
            let plan = b.planner().delete_collection(&name)?;
            b.absorb(plan);
        } else {
            let (owner, field) = pointing(&b.cat, &gone[0]).expect("a collection points at it");
            let plan = b.planner().delete_field(&owner, &field)?;
            b.absorb(plan);
        }
    }

    // 6. Field order, last, over the fields that are there now.
    for t in &target.collections {
        let Some(now) = b.cat.get(t.name.as_str()) else {
            continue;
        };
        let order: Vec<String> = t.fields.iter().map(|f| f.name.to_string()).collect();
        let present: Vec<String> = now
            .fields
            .iter()
            .map(|f| f.name.to_string())
            .filter(|n| order.contains(n))
            .collect();
        let expected: Vec<String> = order.iter().filter(|n| present.contains(n)).cloned().collect();
        if present != expected {
            let plan = b.planner().reorder_fields(t.name.as_str(), &order)?;
            b.absorb(plan);
            if current.contains_key(t.name.as_str()) {
                d.changes
                    .push(change(Action::ReorderFields, t.name.as_str(), None, false, false));
            }
        }
    }

    // 7. Layouts and sort fields last, once every field they name exists.
    for t in &target.collections {
        let Some(now) = b.cat.get(t.name.as_str()) else {
            continue;
        };
        if now.meta != t.meta {
            let patch = CollectionPatch {
                labels: None,
                icon: None,
                meta: Some(t.meta.clone()),
            };
            b.absorb(b.planner().update_collection(t.name.as_str(), patch)?);
        }
    }

    d.plan = b.finish();
    Ok(d)
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::dialect::Postgres;

    fn collection(v: serde_json::Value) -> Collection {
        serde_json::from_value(v).unwrap()
    }

    /// A catalog built the way the server builds one: through the planner.
    fn catalog(cs: &[Collection]) -> Catalog {
        let plan = crate::template::plan_schema(&Postgres, &Catalog::new(), false, cs).unwrap();
        plan.upsert.into_iter().map(|c| (c.name.to_string(), c)).collect()
    }

    fn apply(cat: &Catalog, plan: &SchemaPlan) -> Catalog {
        let mut out = cat.clone();
        for c in &plan.upsert {
            out.insert(c.name.to_string(), c.clone());
        }
        for n in &plan.delete {
            out.remove(n);
        }
        out
    }

    fn base() -> Vec<Collection> {
        vec![
            collection(json!({"name": "authors", "fields": [{"name": "name", "type": "string"}]})),
            collection(json!({"name": "posts", "fields": [
                {"name": "title", "type": "string"},
                {"name": "body", "type": "text", "nullable": true},
                {"name": "author", "type": "big_integer", "nullable": true, "relation": {"kind": "m2o", "collection": "authors", "reverse": "posts"}}
            ]})),
        ]
    }

    #[test]
    fn same_catalog_needs_nothing() {
        let cat = catalog(&base());
        let d = diff(&Postgres, &cat, &take(&cat), false, true).unwrap();
        assert!(d.is_empty(), "{:?}", d.changes);
        assert!(d.plan.ddl.is_empty() && d.plan.upsert.is_empty());
        assert_eq!(take(&cat).hash, hash(&cat));
        // Gaps in field positions do not change the hash.
        let mut gaps = cat.clone();
        for (i, f) in gaps.get_mut("posts").unwrap().fields.iter_mut().enumerate() {
            f.meta.sort = (i * 10) as i32;
        }
        assert_eq!(hash(&gaps), hash(&cat));
    }

    #[test]
    fn brings_an_empty_install_to_the_snapshot() {
        let dev = catalog(&base());
        let d = diff(&Postgres, &Catalog::new(), &take(&dev), false, false).unwrap();
        assert_eq!(
            d.changes
                .iter()
                .filter(|c| c.action == Action::CreateCollection)
                .count(),
            2
        );
        let prod = apply(&Catalog::new(), &d.plan);
        // Applying again finds nothing to do.
        assert!(diff(&Postgres, &prod, &take(&dev), false, false).unwrap().is_empty());
    }

    #[test]
    fn adds_updates_reorders_and_keeps_without_permission() {
        let prod = catalog(&base());
        let mut next = base();
        next.push(collection(
            json!({"name": "tags", "fields": [{"name": "label", "type": "string"}]}),
        ));
        let posts = &mut next[1];
        posts.fields.retain(|f| f.name.as_str() != "body");
        posts.fields.insert(
            0,
            serde_json::from_value(
                json!({"name": "slug", "type": "string", "nullable": true, "meta": {"note": "URL"}}),
            )
            .unwrap(),
        );
        posts.fields.push(
            serde_json::from_value(
                json!({"name": "tags", "type": "alias", "relation": {"kind": "m2m", "collection": "tags"}}),
            )
            .unwrap(),
        );
        posts.labels.insert("ar".into(), "المقالات".into());
        let dev = catalog(&next);

        let d = diff(&Postgres, &prod, &take(&dev), false, false).unwrap();
        let has = |a: Action, f: Option<&str>| d.changes.iter().any(|c| c.action == a && c.field.as_deref() == f);
        assert!(
            has(Action::CreateCollection, None)
                && has(Action::AddField, Some("slug"))
                && has(Action::AddField, Some("tags"))
        );
        assert!(has(Action::UpdateCollection, None) && has(Action::ReorderFields, None));
        let body = d.changes.iter().find(|c| c.field.as_deref() == Some("body")).unwrap();
        assert!(body.destructive && body.skipped);
        let after = apply(&prod, &d.plan);
        assert!(after["posts"].find_field("body").is_some(), "kept without allow_delete");
        assert_eq!(after["posts"].fields[0].name.as_str(), "slug");

        let d = diff(&Postgres, &after, &take(&dev), false, true).unwrap();
        let after = apply(&after, &d.plan);
        assert!(after["posts"].find_field("body").is_none());
        assert!(diff(&Postgres, &after, &take(&dev), false, true).unwrap().is_empty());
    }

    #[test]
    fn deletes_collections_in_dependency_order() {
        let prod = catalog(&base());
        let only_authors = Snapshot {
            majan: VERSION,
            hash: String::new(),
            collections: vec![prod["authors"].clone()],
            adopted: Vec::new(),
        };
        // The reverse alias on authors goes with posts.author.
        let mut target = only_authors.clone();
        target.collections[0].fields.retain(|f| f.name.as_str() != "posts");
        let d = diff(&Postgres, &prod, &target, false, true).unwrap();
        let after = apply(&prod, &d.plan);
        assert!(!after.contains_key("posts"));
        assert!(after["authors"].find_field("posts").is_none());
        // Without permission nothing is dropped.
        let d = diff(&Postgres, &prod, &target, false, false).unwrap();
        assert!(d.plan.delete.is_empty() && d.changes.iter().filter(|c| c.destructive).all(|c| c.skipped));
    }

    #[test]
    fn type_and_relation_changes_are_conflicts() {
        let prod = catalog(&base());
        let mut s = take(&prod);
        let posts = s.collections.iter_mut().find(|c| c.name.as_str() == "posts").unwrap();
        posts
            .fields
            .iter_mut()
            .find(|f| f.name.as_str() == "title")
            .unwrap()
            .kind = crate::schema::FieldType::Integer;
        let d = diff(&Postgres, &prod, &s, false, true).unwrap();
        assert_eq!(d.conflicts.len(), 1);
        assert!(d.plan.ddl.is_empty() && d.plan.upsert.is_empty());
    }

    #[test]
    fn bad_snapshots_are_refused() {
        let prod = catalog(&base());
        let mut s = take(&prod);
        s.majan = 99;
        assert!(diff(&Postgres, &prod, &s, false, true).is_err());
        let mut s = take(&prod);
        s.collections.retain(|c| c.name.as_str() != "authors");
        assert!(check(&s).is_err(), "posts.author points at a missing collection");
        let mut s = take(&prod);
        s.collections.push(s.collections[0].clone());
        assert!(check(&s).is_err());
        let mut s = take(&prod);
        s.collections[0].name = Ident::parse("majan_admins").unwrap();
        assert!(check(&s).is_err());
    }
}
