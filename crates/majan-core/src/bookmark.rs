//! Saved views ("bookmarks") of a collection: a name plus the filter, sort,
//! search and layout the panel lists the items with.
//!
//! A view is personal (its owner only), for a panel role, or for everyone.
//! Shared views are made by platform users and carry no tenant, so they
//! apply in every tenant, like the collection's default layout. A view never
//! widens access: the items are still read through the viewer's policies.
//!
//! Views live outside the collection definition, so [`follow_rename`] and
//! [`reconcile`] keep their field names right when the data model changes.

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::error::{CoreError, CoreResult};
use crate::filter::Filter;
use crate::layout::{self, Layout};
use crate::schema::{Collection, FieldType};

pub const MAX_NAME: usize = 80;
pub const MAX_SEARCH: usize = 200;
pub const MAX_SORT: usize = 3;
/// Size of the filter as JSON, in bytes.
pub const MAX_FILTER: usize = 8 * 1024;
/// Views one admin may own across all collections.
pub const MAX_PER_OWNER: i64 = 200;

/// What a view shows. Every part is optional: a view with only a filter
/// keeps the collection's own layout and sort.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct View {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub layout: Option<Layout>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub search: Option<String>,
    /// Field names; a leading `-` sorts descending.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub sort: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub filter: Option<Value>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Scope {
    Personal,
    Role,
    Everyone,
}

impl Scope {
    pub fn as_str(self) -> &'static str {
        match self {
            Scope::Personal => "personal",
            Scope::Role => "role",
            Scope::Everyone => "everyone",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "personal" => Some(Scope::Personal),
            "role" => Some(Scope::Role),
            "everyone" => Some(Scope::Everyone),
            _ => None,
        }
    }
}

/// Who a stored view belongs to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Owner {
    pub scope: Scope,
    /// The owner of a personal view.
    pub admin: Option<i64>,
    /// The panel role of a role view.
    pub role: Option<String>,
    pub tenant: Option<i64>,
}

/// The panel user asking.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Viewer {
    pub admin: i64,
    pub role: String,
    pub tenant: Option<i64>,
    /// A platform user (not bound to a tenant) who may manage shared views.
    pub platform: bool,
}

/// Whether `v` sees the view. Shared views without a tenant apply
/// everywhere; one with a tenant applies only there.
pub fn visible(o: &Owner, v: &Viewer) -> bool {
    let tenant_ok = o.tenant.is_none() || o.tenant == v.tenant;
    match o.scope {
        Scope::Personal => o.admin == Some(v.admin) && o.tenant == v.tenant,
        Scope::Role => tenant_ok && o.role.as_deref() == Some(v.role.as_str()),
        Scope::Everyone => tenant_ok,
    }
}

/// Whether `v` may change or delete the view: its owner, or a platform user
/// for shared views.
pub fn may_manage(o: &Owner, v: &Viewer) -> bool {
    match o.scope {
        Scope::Personal => o.admin == Some(v.admin) && o.tenant == v.tenant,
        Scope::Role | Scope::Everyone => v.platform,
    }
}

/// The owner a new view gets, or why `v` may not make it.
pub fn owner_for(v: &Viewer, scope: Scope, role: Option<String>) -> CoreResult<Owner> {
    match scope {
        Scope::Personal => {
            if role.is_some() {
                return Err(bad("a personal view has no role".into()));
            }
            Ok(Owner {
                scope,
                admin: Some(v.admin),
                role: None,
                tenant: v.tenant,
            })
        }
        Scope::Role | Scope::Everyone => {
            if !v.platform {
                return Err(CoreError::Forbidden);
            }
            let role = match (scope, role) {
                (Scope::Role, Some(r)) if !r.trim().is_empty() => Some(r),
                (Scope::Role, _) => return Err(bad("a role view needs `role`".into())),
                (_, None) => None,
                (_, Some(_)) => return Err(bad("a view for everyone has no role".into())),
            };
            Ok(Owner {
                scope,
                admin: None,
                role,
                tenant: None,
            })
        }
    }
}

fn bad(msg: String) -> CoreError {
    CoreError::InvalidConfig(format!("view: {msg}"))
}

/// A field the view may filter on: any field (relations through `_some` and
/// nested conditions), or a system column.
pub(crate) fn filterable(c: &Collection, name: &str) -> bool {
    match c.find_field(name) {
        Some(f) => f.kind != FieldType::Encrypted,
        None => matches!(name, "id" | "created_at" | "updated_at"),
    }
}

/// A column the view may sort by: a plain field or a system column.
pub(crate) fn sortable(c: &Collection, name: &str) -> bool {
    let name = name.strip_prefix('-').unwrap_or(name);
    match c.find_field(name) {
        Some(f) => f.relation.is_none() && !matches!(f.kind, FieldType::Alias | FieldType::Encrypted),
        None => matches!(name, "id" | "created_at" | "updated_at"),
    }
}

/// Rewrites the field names at the top level of a filter (`_and` / `_or`
/// groups included): `rename` gives the new name, or `None` to drop the
/// condition. Groups left empty are dropped; `None` means nothing is left.
pub(crate) fn map_fields(v: &Value, rename: &dyn Fn(&str) -> Option<String>) -> Option<Value> {
    let Some(obj) = v.as_object() else {
        return Some(v.clone());
    };
    let mut out = Map::new();
    for (k, inner) in obj {
        match k.as_str() {
            "_and" | "_or" => {
                let kids: Vec<Value> = inner
                    .as_array()
                    .map(|a| a.iter().filter_map(|x| map_fields(x, rename)).collect())
                    .unwrap_or_default();
                if !kids.is_empty() {
                    out.insert(k.clone(), Value::Array(kids));
                }
            }
            field => {
                if let Some(to) = rename(field) {
                    out.insert(to, inner.clone());
                }
            }
        }
    }
    (!out.is_empty()).then_some(Value::Object(out))
}

/// The top-level field names a filter uses.
pub(crate) fn filter_fields(v: &Value, out: &mut Vec<String>) {
    let Some(obj) = v.as_object() else { return };
    for (k, inner) in obj {
        match k.as_str() {
            "_and" | "_or" => inner
                .as_array()
                .into_iter()
                .flatten()
                .for_each(|x| filter_fields(x, out)),
            field => out.push(field.to_owned()),
        }
    }
}

/// Checks a view's name and every part against the collection.
pub fn check(c: &Collection, name: &str, view: &View) -> CoreResult<()> {
    let name = name.trim();
    if name.is_empty() || name.chars().count() > MAX_NAME {
        return Err(bad(format!("the name must have 1 to {MAX_NAME} characters")));
    }
    if view.search.as_ref().is_some_and(|s| s.chars().count() > MAX_SEARCH) {
        return Err(bad(format!("the search text is longer than {MAX_SEARCH} characters")));
    }
    if view.sort.len() > MAX_SORT {
        return Err(bad(format!("at most {MAX_SORT} sort fields")));
    }
    for s in &view.sort {
        if !sortable(c, s) {
            return Err(bad(format!("cannot sort by `{s}`")));
        }
    }
    if let Some(f) = &view.filter {
        if serde_json::to_string(f).map_or(true, |s| s.len() > MAX_FILTER) {
            return Err(bad(format!("the filter is larger than {MAX_FILTER} bytes")));
        }
        Filter::parse(f)?;
        let mut names = Vec::new();
        filter_fields(f, &mut names);
        if let Some(n) = names.iter().find(|n| !filterable(c, n)) {
            return Err(bad(format!("unknown field `{n}` in the filter")));
        }
    }
    if let Some(l) = &view.layout {
        // Extension layouts are set only by platform admins, on the collection.
        if matches!(l, Layout::Extension { .. }) {
            return Err(bad("a saved view cannot use an extension layout".into()));
        }
        layout::check(c, l)?;
    }
    Ok(())
}

/// Points the view at a renamed field of its collection.
pub fn follow_rename(view: &mut View, from: &str, to: &str) {
    if let Some(l) = &mut view.layout {
        layout::follow_rename(l, from, to);
    }
    for s in &mut view.sort {
        let desc = s.starts_with('-');
        if s.trim_start_matches('-') == from {
            *s = if desc { format!("-{to}") } else { to.to_owned() };
        }
    }
    if let Some(f) = &view.filter {
        view.filter = map_fields(f, &|k| Some(if k == from { to.to_owned() } else { k.to_owned() }));
    }
}

/// After fields were removed or changed: drops the parts that no longer fit.
/// A dropped filter condition shows more items, never items the viewer may
/// not read (policies still apply).
pub fn reconcile(c: &Collection, view: &mut View) {
    view.layout = view.layout.take().and_then(|l| layout::reconciled(c, l));
    view.sort.retain(|s| sortable(c, s));
    if let Some(f) = &view.filter {
        view.filter = map_fields(f, &|k| filterable(c, k).then(|| k.to_owned()));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn tasks() -> Collection {
        serde_json::from_value(json!({
            "name": "tasks",
            "fields": [
                {"name": "title", "type": "string"},
                {"name": "status", "type": "string", "rules": {"choices": ["todo", "done"]}},
                {"name": "due", "type": "date", "nullable": true},
                {"name": "owner", "type": "big_integer", "nullable": true, "relation": {"kind": "m2o", "collection": "people"}}
            ]
        }))
        .unwrap()
    }

    fn viewer(admin: i64, role: &str, tenant: Option<i64>) -> Viewer {
        Viewer {
            admin,
            role: role.into(),
            tenant,
            platform: tenant.is_none(),
        }
    }

    #[test]
    fn who_sees_and_manages_a_view() {
        let me = viewer(1, "editor", Some(7));
        let colleague = viewer(2, "editor", Some(7));
        let other_tenant = viewer(1, "editor", Some(8));
        let platform = viewer(3, "admin", None);

        let mine = owner_for(&me, Scope::Personal, None).unwrap();
        assert!(visible(&mine, &me) && may_manage(&mine, &me));
        assert!(!visible(&mine, &colleague) && !may_manage(&mine, &colleague));
        // Same admin id in another tenant is someone else.
        assert!(!visible(&mine, &other_tenant));
        assert!(!visible(&mine, &platform) && !may_manage(&mine, &platform));

        // Only platform users share views, and shared views have no tenant.
        assert_eq!(owner_for(&me, Scope::Everyone, None), Err(CoreError::Forbidden));
        assert_eq!(
            owner_for(&me, Scope::Role, Some("editor".into())),
            Err(CoreError::Forbidden)
        );
        let editors = owner_for(&platform, Scope::Role, Some("editor".into())).unwrap();
        assert_eq!(editors.tenant, None);
        assert!(visible(&editors, &me) && visible(&editors, &other_tenant));
        assert!(!visible(&editors, &platform));
        assert!(!may_manage(&editors, &me) && may_manage(&editors, &platform));
        let all = owner_for(&platform, Scope::Everyone, None).unwrap();
        assert!(visible(&all, &me) && visible(&all, &platform) && !may_manage(&all, &colleague));

        // A shared view bound to a tenant stays in it.
        let tenant_role = Owner {
            scope: Scope::Role,
            admin: None,
            role: Some("editor".into()),
            tenant: Some(7),
        };
        assert!(visible(&tenant_role, &colleague) && !visible(&tenant_role, &other_tenant));

        assert!(owner_for(&platform, Scope::Role, None).is_err());
        assert!(owner_for(&platform, Scope::Everyone, Some("x".into())).is_err());
        assert!(owner_for(&me, Scope::Personal, Some("x".into())).is_err());
    }

    #[test]
    fn views_are_checked() {
        let c = tasks();
        let ok: View = serde_json::from_value(json!({
            "layout": {"type": "kanban", "group": "status", "title": "title"},
            "search": "report", "sort": ["-due", "id"],
            "filter": {"_and": [{"status": {"_eq": "todo"}}, {"owner": {"name": {"_eq": "x"}}}]}
        }))
        .unwrap();
        assert!(check(&c, "My open tasks", &ok).is_ok());
        assert!(check(&c, "  ", &ok).is_err());
        assert!(check(&c, &"x".repeat(MAX_NAME + 1), &ok).is_err());
        let with = |v: Value| -> View { serde_json::from_value(v).unwrap() };
        assert!(check(&c, "v", &with(json!({"sort": ["nope"]}))).is_err());
        assert!(check(&c, "v", &with(json!({"sort": ["owner"]}))).is_err());
        assert!(check(&c, "v", &with(json!({"sort": ["a", "b", "c", "d"]}))).is_err());
        assert!(check(&c, "v", &with(json!({"filter": {"nope": {"_eq": 1}}}))).is_err());
        assert!(check(&c, "v", &with(json!({"filter": {"_or": [{"nope": {"_eq": 1}}]}}))).is_err());
        assert!(check(&c, "v", &with(json!({"filter": {"status": {"_like": 1}}}))).is_err());
        assert!(check(
            &c,
            "v",
            &with(json!({"filter": {"title": {"_in": ["x".repeat(MAX_FILTER)]}}}))
        )
        .is_err());
        assert!(check(
            &c,
            "v",
            &with(json!({"layout": {"type": "calendar", "start": "title"}}))
        )
        .is_err());
        assert!(check(&c, "v", &with(json!({"search": "x".repeat(MAX_SEARCH + 1)}))).is_err());
        assert!(serde_json::from_value::<View>(json!({"columns": []})).is_err());
        assert!(
            check(&c, "v", &with(json!({"layout": {"type": "extension", "extension": "demo.timeline"}}))).is_err(),
            "extension layouts belong to the collection"
        );
    }

    #[test]
    fn views_follow_renames_and_deletes() {
        let mut c = tasks();
        let mut v: View = serde_json::from_value(json!({
            "layout": {"type": "kanban", "group": "status", "title": "title"},
            "sort": ["-status", "due"],
            "filter": {"_and": [{"status": {"_eq": "todo"}}, {"_or": [{"due": {"_null": true}}]}]}
        }))
        .unwrap();
        follow_rename(&mut v, "status", "stage");
        assert_eq!(v.sort, vec!["-stage", "due"]);
        assert_eq!(
            v.filter,
            Some(json!({"_and": [{"stage": {"_eq": "todo"}}, {"_or": [{"due": {"_null": true}}]}]}))
        );
        assert_eq!(
            v.layout,
            Some(Layout::Kanban {
                group: "stage".into(),
                title: Some("title".into())
            })
        );

        // The data model renamed `status` too; then `due` is deleted.
        c.fields.iter_mut().find(|f| f.name.as_str() == "status").unwrap().name =
            crate::ident::Ident::parse("stage").unwrap();
        c.fields.retain(|f| f.name.as_str() != "due");
        reconcile(&c, &mut v);
        assert_eq!(v.sort, vec!["-stage"]);
        assert_eq!(v.filter, Some(json!({"_and": [{"stage": {"_eq": "todo"}}]})));
        assert!(v.layout.is_some());

        // Without the group field the board goes, and so does the filter.
        c.fields.retain(|f| f.name.as_str() != "stage");
        reconcile(&c, &mut v);
        assert_eq!((v.layout, v.filter, v.sort.len()), (None, None, 0));
    }
}
