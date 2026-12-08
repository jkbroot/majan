//! The app panel: a second, configurable panel for the people who use the
//! data every day (staff, back office, customers), not the people who build
//! the backend.
//!
//! Platform users describe a panel as data: navigation groups, *resources*
//! (a collection with its list columns, sort, search, quick filters, tabs and
//! form layout) and *dashboards* (a grid of widgets). This module checks a
//! panel against the data model ([`check`]), keeps it right when the data
//! model changes ([`follow_rename`], [`reconcile`]) and cuts it down to what
//! one viewer may see ([`for_viewer`], [`visible_collections`]).
//!
//! A panel never widens access. Everything a viewer reads or writes still goes
//! through their own policies; hidden, read-only and conditional fields, the
//! resource actions and list filters are presentation only.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::bookmark::{filter_fields, filterable, map_fields, sortable};
use crate::dashboard::{self, TimeBucket, WidgetQuery};
use crate::ddl::Catalog;
use crate::dialect::Postgres;
use crate::error::{CoreError, CoreResult};
use crate::filter::Filter;
use crate::ident::Ident;
use crate::layout::{date, shown};
use crate::permission::AccessScope;
use crate::schema::{Collection, FILES, FieldType, Relation, is_system_collection};

pub type Labels = BTreeMap<String, String>;

pub const MAX_KEY: usize = 40;
/// Columns every collection has besides its own fields.
pub const SYSTEM_COLUMNS: [&str; 3] = ["id", "created_at", "updated_at"];
pub const MAX_ROLES: usize = 50;
pub const MAX_RESOURCES: usize = 60;
pub const MAX_DASHBOARDS: usize = 20;
pub const MAX_WIDGETS: usize = 40;
pub const MAX_NAV_GROUPS: usize = 20;
pub const MAX_NAV_ITEMS: usize = 120;
pub const MAX_COLUMNS: usize = 20;
pub const MAX_FORM_FIELDS: usize = 200;
pub const MAX_TABS: usize = 12;
pub const MAX_SECTIONS: usize = 30;
pub const MAX_LINKS: usize = 12;
/// Markdown widget text, per language.
pub const MAX_MARKDOWN: usize = 20_000;
/// A whole panel as JSON, in bytes.
pub const MAX_SIZE: usize = 512 * 1024;
const MAX_LABEL: usize = 120;
const MAX_HINT: usize = 500;
const MAX_FILTER: usize = 8 * 1024;

/// A whole panel. Its key is stored next to it, not inside.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Panel {
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub title: Labels,
    /// App roles that may enter (with the roles that inherit from them).
    /// Empty: every app user whose policies grant panel access.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub roles: Vec<String>,
    /// Accent colour, `#rrggbb`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<String>,
    /// The page opened after sign-in; the first navigation item when unset.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub home: Option<Target>,
    #[serde(default)]
    pub navigation: Vec<NavGroup>,
    #[serde(default)]
    pub resources: Vec<Resource>,
    #[serde(default)]
    pub dashboards: Vec<Dashboard>,
}

/// Where a navigation item, link or stat leads.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum Target {
    Resource {
        key: String,
    },
    Dashboard {
        key: String,
    },
    /// `https://…`, `http://…` or a path on this site (`/…`).
    Url {
        url: String,
    },
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NavGroup {
    /// No label: the items show without a heading.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub label: Labels,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon: Option<String>,
    #[serde(default)]
    pub items: Vec<NavItem>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NavItem {
    pub target: Target,
    /// Defaults to the resource's or dashboard's own label.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub label: Labels,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon: Option<String>,
    /// Shown only to these roles (empty: everyone in the panel).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub roles: Vec<String>,
}

const fn yes() -> bool {
    true
}

/// What the panel offers on a resource. Policies decide what really works;
/// these can only hide buttons.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Actions {
    #[serde(default = "yes")]
    pub create: bool,
    #[serde(default = "yes")]
    pub update: bool,
    #[serde(default = "yes")]
    pub delete: bool,
}

impl Default for Actions {
    fn default() -> Self {
        Actions {
            create: true,
            update: true,
            delete: true,
        }
    }
}

/// A collection as the panel shows it. Only `key` and `collection` are
/// required: without columns or a form the panel builds them from the fields.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Resource {
    pub key: String,
    pub collection: String,
    /// Plural label (navigation, list title); the collection's labels when empty.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub label: Labels,
    /// Singular label ("New order").
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub singular: Labels,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub roles: Vec<String>,
    #[serde(default)]
    pub actions: Actions,
    #[serde(default)]
    pub list: ListSpec,
    #[serde(default)]
    pub form: FormSpec,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ListSpec {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub columns: Vec<Column>,
    /// A field, `-field` for descending.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sort: Option<String>,
    /// Text fields the search box looks in (all text fields when empty).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub search: Vec<String>,
    /// Fields offered as quick filters above the list.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub filters: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub per_page: Option<u32>,
    /// Always applied to the list.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub filter: Option<Value>,
    /// Tabs above the list, each with its own filter ("Pending", "Shipped").
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tabs: Vec<ListTab>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ListTab {
    pub key: String,
    #[serde(default)]
    pub label: Labels,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub filter: Option<Value>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Display {
    /// As the field's interface shows it.
    #[default]
    Auto,
    /// A coloured pill (choices, statuses).
    Badge,
    /// A thumbnail of a file field.
    Image,
    /// "3 days ago" for dates.
    Relative,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Column {
    pub field: String,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub label: Labels,
    #[serde(default)]
    pub display: Display,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FormSpec {
    /// One tab without a label shows no tab bar.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tabs: Vec<FormTab>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FormTab {
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub label: Labels,
    #[serde(default)]
    pub sections: Vec<Section>,
}

const fn two() -> u8 {
    2
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Section {
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub label: Labels,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub description: Labels,
    /// Grid columns, 1 to 4.
    #[serde(default = "two")]
    pub columns: u8,
    #[serde(default)]
    pub collapsed: bool,
    #[serde(default)]
    pub fields: Vec<FormField>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FormField {
    pub field: String,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub label: Labels,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub hint: Labels,
    /// Grid columns taken, up to the section's; the whole row when unset.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub span: Option<u8>,
    #[serde(default)]
    pub readonly: bool,
    #[serde(default)]
    pub hidden_on_create: bool,
    #[serde(default)]
    pub hidden_on_edit: bool,
    /// Shown only while another field of the form matches.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub when: Option<Condition>,
    /// Set for a viewer whose policies do not let them change the field.
    #[serde(default, skip_deserializing, skip_serializing_if = "std::ops::Not::not")]
    pub locked: bool,
}

pub use crate::form::{Condition, ConditionOp};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Dashboard {
    pub key: String,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub label: Labels,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub roles: Vec<String>,
    /// In reading order on a 12-column grid.
    #[serde(default)]
    pub widgets: Vec<Widget>,
}

const fn four() -> u8 {
    4
}
const fn one() -> u8 {
    1
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Widget {
    /// Stable within its dashboard; the data route names it.
    pub id: String,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub title: Labels,
    /// Columns of the 12-column grid.
    #[serde(default = "four")]
    pub span: u8,
    /// Height in rows, 1 to 4.
    #[serde(default = "one")]
    pub rows: u8,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub roles: Vec<String>,
    pub kind: WidgetKind,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Tone {
    Primary,
    Success,
    Warning,
    Danger,
    Info,
    Neutral,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ChartType {
    Bar,
    Line,
    Area,
    Pie,
}

const fn five() -> u32 {
    5
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum WidgetKind {
    /// One number (count, sum, average…), optionally with a trend line.
    Stat {
        query: WidgetQuery,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        trend: Option<TimeBucket>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        tone: Option<Tone>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        prefix: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        suffix: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        link: Option<Target>,
    },
    /// An aggregate grouped by a field or by time.
    Chart {
        chart: ChartType,
        query: WidgetQuery,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        tone: Option<Tone>,
    },
    /// The latest items of a resource as a small table.
    Table {
        resource: String,
        columns: Vec<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        sort: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        filter: Option<Value>,
        #[serde(default = "five")]
        limit: u32,
    },
    /// Items of a resource as a list of titles.
    List {
        resource: String,
        title: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        subtitle: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        sort: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        filter: Option<Value>,
        #[serde(default = "five")]
        limit: u32,
    },
    /// Text written by the builder, per language.
    Markdown { body: Labels },
    /// Shortcuts to resources, dashboards or pages.
    Links { links: Vec<Link> },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Link {
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub label: Labels,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon: Option<String>,
    pub target: Target,
}

// ---- checks -----------------------------------------------------------------

fn bad(msg: impl Into<String>) -> CoreError {
    CoreError::InvalidConfig(format!("panel: {}", msg.into()))
}

/// A panel's key: an identifier of at most [`MAX_KEY`] bytes.
pub fn check_key(key: &str) -> CoreResult<()> {
    if key.len() > MAX_KEY {
        return Err(bad(format!("the key is longer than {MAX_KEY} characters")));
    }
    Ident::parse(key).map(|_| ())
}

fn check_labels(l: &Labels, max: usize, what: &str) -> CoreResult<()> {
    if l.len() > 20 {
        return Err(bad(format!("{what}: too many languages")));
    }
    for (lang, text) in l {
        let lang_ok = !lang.is_empty()
            && lang.len() <= 10
            && lang
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_');
        if !lang_ok {
            return Err(bad(format!("{what}: bad language code `{lang}`")));
        }
        if text.chars().count() > max {
            return Err(bad(format!("{what} is longer than {max} characters")));
        }
    }
    Ok(())
}

fn check_icon(icon: &Option<String>) -> CoreResult<()> {
    match icon {
        Some(i)
            if i.is_empty()
                || i.len() > 64
                || !i.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_') =>
        {
            Err(bad(format!("bad icon name `{i}`")))
        }
        _ => Ok(()),
    }
}

fn check_color(c: &Option<String>) -> CoreResult<()> {
    match c {
        Some(c) if !(c.len() == 7 && c.starts_with('#') && c[1..].bytes().all(|b| b.is_ascii_hexdigit())) => {
            Err(bad(format!("the colour must look like #10b981, not `{c}`")))
        }
        _ => Ok(()),
    }
}

/// Web links only: no `javascript:`, `data:` or protocol-relative URLs.
fn check_url(url: &str) -> CoreResult<()> {
    let ok = url.len() <= 2000
        && !url.chars().any(|c| c.is_whitespace() || c.is_control())
        && (url.starts_with("https://")
            || url.starts_with("http://")
            || (url.starts_with('/') && !url.starts_with("//") && !url.starts_with("/\\")));
    if ok {
        Ok(())
    } else {
        Err(bad(format!(
            "links must start with https://, http:// or /, not `{url}`"
        )))
    }
}

fn check_roles(list: &[String], known: Option<&BTreeSet<String>>) -> CoreResult<()> {
    if list.len() > MAX_ROLES {
        return Err(bad(format!("at most {MAX_ROLES} roles")));
    }
    for (i, r) in list.iter().enumerate() {
        if r.trim().is_empty() || r.len() > 64 {
            return Err(bad("role names have 1 to 64 characters"));
        }
        if list[..i].contains(r) {
            return Err(bad(format!("role `{r}` is listed twice")));
        }
        if known.is_some_and(|k| !k.contains(r)) {
            return Err(bad(format!("unknown app role `{r}`")));
        }
    }
    Ok(())
}

/// A user collection of the catalog (system tables have their own screens).
fn user_collection<'a>(catalog: &'a Catalog, name: &str) -> CoreResult<&'a Collection> {
    if is_system_collection(name) {
        return Err(bad(format!("`{name}` is a system collection")));
    }
    catalog
        .get(name)
        .ok_or_else(|| bad(format!("unknown collection `{name}`")))
}

fn check_filter(c: &Collection, f: &Value) -> CoreResult<()> {
    if serde_json::to_string(f).map_or(true, |s| s.len() > MAX_FILTER) {
        return Err(bad(format!("a filter is larger than {MAX_FILTER} bytes")));
    }
    Filter::parse(f)?;
    let mut names = Vec::new();
    filter_fields(f, &mut names);
    match names.iter().find(|n| !filterable(c, n)) {
        Some(n) => Err(bad(format!("unknown field `{n}` in a filter of `{}`", c.name))),
        None => Ok(()),
    }
}

fn check_sort(c: &Collection, s: &Option<String>) -> CoreResult<()> {
    match s {
        Some(s) if !sortable(c, s) => Err(bad(format!("cannot sort `{}` by `{s}`", c.name))),
        _ => Ok(()),
    }
}

fn is_file(c: &Collection, name: &str) -> bool {
    c.find_field(name)
        .is_some_and(|f| matches!(&f.relation, Some(Relation::M2o { collection, .. }) if collection.as_str() == FILES))
}

fn display_fits(c: &Collection, col: &Column) -> bool {
    match col.display {
        Display::Image => is_file(c, &col.field),
        Display::Relative => date(c, &col.field).is_ok(),
        Display::Auto | Display::Badge => true,
    }
}

fn searchable(c: &Collection, name: &str) -> bool {
    c.find_field(name)
        .is_some_and(|f| f.relation.is_none() && matches!(f.kind, FieldType::String | FieldType::Text))
}

/// Quick filters: plain values, many-to-one relations, dates.
fn quick_filter(c: &Collection, name: &str) -> bool {
    match c.find_field(name) {
        Some(f) => !f.is_alias() && !matches!(f.kind, FieldType::Json | FieldType::Encrypted),
        None => matches!(name, "created_at" | "updated_at"),
    }
}

fn unique_key(seen: &mut BTreeSet<String>, key: &str, what: &str) -> CoreResult<()> {
    Ident::parse(key).map_err(|_| bad(format!("bad {what} key `{key}`")))?;
    if key.len() > MAX_KEY {
        return Err(bad(format!("{what} key `{key}` is too long")));
    }
    if !seen.insert(key.to_owned()) {
        return Err(bad(format!("{what} key `{key}` is used twice")));
    }
    Ok(())
}

fn check_resource(r: &Resource, catalog: &Catalog, roles: Option<&BTreeSet<String>>) -> CoreResult<()> {
    let c = user_collection(catalog, &r.collection)?;
    check_labels(&r.label, MAX_LABEL, "a resource label")?;
    check_labels(&r.singular, MAX_LABEL, "a resource label")?;
    check_icon(&r.icon)?;
    check_roles(&r.roles, roles)?;
    let l = &r.list;
    if l.columns.len() > MAX_COLUMNS {
        return Err(bad(format!("at most {MAX_COLUMNS} columns")));
    }
    for (i, col) in l.columns.iter().enumerate() {
        if l.columns[..i].iter().any(|x| x.field == col.field) {
            return Err(bad(format!("column `{}` is listed twice", col.field)));
        }
        shown(c, &col.field).map_err(|e| bad(format!("`{}`: {e}", r.key)))?;
        check_labels(&col.label, MAX_LABEL, "a column label")?;
        if !display_fits(c, col) {
            return Err(bad(format!(
                "column `{}` cannot be shown as {:?}",
                col.field, col.display
            )));
        }
    }
    check_sort(c, &l.sort)?;
    if l.search.len() > 10 || l.filters.len() > 10 {
        return Err(bad("at most 10 search fields and 10 quick filters"));
    }
    if let Some(s) = l.search.iter().find(|s| !searchable(c, s)) {
        return Err(bad(format!("`{s}` is not a text field to search in")));
    }
    if let Some(f) = l.filters.iter().find(|f| !quick_filter(c, f)) {
        return Err(bad(format!("`{f}` cannot be a quick filter")));
    }
    if l.per_page.is_some_and(|n| !(5..=100).contains(&n)) {
        return Err(bad("a page has 5 to 100 rows"));
    }
    if let Some(f) = &l.filter {
        check_filter(c, f)?;
    }
    if l.tabs.len() > MAX_TABS {
        return Err(bad(format!("at most {MAX_TABS} list tabs")));
    }
    let mut keys = BTreeSet::new();
    for t in &l.tabs {
        unique_key(&mut keys, &t.key, "tab")?;
        check_labels(&t.label, MAX_LABEL, "a tab label")?;
        if let Some(f) = &t.filter {
            check_filter(c, f)?;
        }
    }
    check_form(c, &r.form)
}

fn form_fields(form: &FormSpec) -> impl Iterator<Item = &FormField> {
    form.tabs.iter().flat_map(|t| &t.sections).flat_map(|s| &s.fields)
}

fn check_form(c: &Collection, form: &FormSpec) -> CoreResult<()> {
    if form.tabs.len() > MAX_TABS {
        return Err(bad(format!("at most {MAX_TABS} form tabs")));
    }
    let names: Vec<&str> = form_fields(form).map(|f| f.field.as_str()).collect();
    if names.len() > MAX_FORM_FIELDS {
        return Err(bad(format!("at most {MAX_FORM_FIELDS} form fields")));
    }
    for t in &form.tabs {
        check_labels(&t.label, MAX_LABEL, "a tab label")?;
        if t.sections.len() > MAX_SECTIONS {
            return Err(bad(format!("at most {MAX_SECTIONS} sections in a tab")));
        }
        for s in &t.sections {
            check_labels(&s.label, MAX_LABEL, "a section label")?;
            check_labels(&s.description, MAX_HINT, "a section description")?;
            if !(1..=4).contains(&s.columns) {
                return Err(bad("a section has 1 to 4 columns"));
            }
            for f in &s.fields {
                if c.find_field(&f.field).is_none() {
                    return Err(bad(format!("unknown field `{}` in the form of `{}`", f.field, c.name)));
                }
                check_labels(&f.label, MAX_LABEL, "a field label")?;
                check_labels(&f.hint, MAX_HINT, "a field hint")?;
                if f.span.is_some_and(|n| n == 0 || n > s.columns) {
                    return Err(bad(format!("`{}` spans more columns than its section has", f.field)));
                }
                if let Some(w) = &f.when {
                    if w.field == f.field || !names.contains(&w.field.as_str()) {
                        return Err(bad(format!(
                            "`{}` depends on `{}`, which is not another field of the form",
                            f.field, w.field
                        )));
                    }
                    w.shape()
                        .map_err(|m| bad(format!("the condition on `{}` {m}", f.field)))?;
                }
            }
        }
    }
    for (i, n) in names.iter().enumerate() {
        if names[..i].contains(n) {
            return Err(bad(format!("`{n}` is twice in the form")));
        }
    }
    Ok(())
}

fn check_target(t: &Target, p: &Panel) -> CoreResult<()> {
    match t {
        Target::Resource { key } if !p.resources.iter().any(|r| &r.key == key) => {
            Err(bad(format!("unknown resource `{key}`")))
        }
        Target::Dashboard { key } if !p.dashboards.iter().any(|d| &d.key == key) => {
            Err(bad(format!("unknown dashboard `{key}`")))
        }
        Target::Url { url } => check_url(url),
        _ => Ok(()),
    }
}

/// A widget query runs: the dashboard compiler accepts it against the catalog.
fn check_query(catalog: &Catalog, q: &WidgetQuery) -> CoreResult<()> {
    let c = user_collection(catalog, &q.collection)?;
    if let Some(f) = &q.filter {
        check_filter(c, f)?;
    }
    // A count ignores its field, but a stored one must still name a column.
    if let Some(name) = &q.field {
        if !c
            .find_field(name)
            .is_some_and(|f| f.relation.is_none() && !f.is_alias())
            && !SYSTEM_COLUMNS.contains(&name.as_str())
        {
            return Err(bad(format!("unknown field `{name}`")));
        }
    }
    if q.limit.is_some_and(|n| n > 500) {
        return Err(bad("a chart has at most 500 points"));
    }
    dashboard::compile(&Postgres, c, q, &AccessScope::full()).map(|_| ())
}

fn resource_of<'a>(p: &'a Panel, key: &str) -> CoreResult<&'a Resource> {
    p.resources
        .iter()
        .find(|r| r.key == key)
        .ok_or_else(|| bad(format!("unknown resource `{key}`")))
}

fn check_widget(w: &Widget, p: &Panel, catalog: &Catalog, roles: Option<&BTreeSet<String>>) -> CoreResult<()> {
    check_labels(&w.title, MAX_LABEL, "a widget title")?;
    check_roles(&w.roles, roles)?;
    if !(1..=12).contains(&w.span) || !(1..=4).contains(&w.rows) {
        return Err(bad(format!(
            "widget `{}` must span 1 to 12 columns and 1 to 4 rows",
            w.id
        )));
    }
    let short = |s: &Option<String>| s.as_ref().is_some_and(|s| s.chars().count() > 20);
    match &w.kind {
        WidgetKind::Stat {
            query,
            trend,
            prefix,
            suffix,
            link,
            ..
        } => {
            if query.group_by.is_some() || query.time_bucket.is_some() {
                return Err(bad(format!("stat `{}` shows one number: no grouping", w.id)));
            }
            check_query(catalog, query)?;
            if let Some(t) = trend {
                check_query(
                    catalog,
                    &WidgetQuery {
                        time_bucket: Some(*t),
                        ..query.clone()
                    },
                )?;
            }
            if short(prefix) || short(suffix) {
                return Err(bad("a prefix or suffix has at most 20 characters"));
            }
            if let Some(t) = link {
                check_target(t, p)?;
            }
        }
        WidgetKind::Chart { query, .. } => {
            if query.group_by.is_none() == query.time_bucket.is_none() {
                return Err(bad(format!("chart `{}` groups by a field or by time", w.id)));
            }
            check_query(catalog, query)?;
        }
        WidgetKind::Table {
            resource,
            columns,
            sort,
            filter,
            limit,
        } => {
            let c = user_collection(catalog, &resource_of(p, resource)?.collection)?;
            if columns.is_empty() || columns.len() > 8 {
                return Err(bad(format!("table `{}` has 1 to 8 columns", w.id)));
            }
            for col in columns {
                shown(c, col)?;
            }
            check_list_part(c, sort, filter, *limit)?;
        }
        WidgetKind::List {
            resource,
            title,
            subtitle,
            sort,
            filter,
            limit,
        } => {
            let c = user_collection(catalog, &resource_of(p, resource)?.collection)?;
            shown(c, title)?;
            if let Some(s) = subtitle {
                shown(c, s)?;
            }
            check_list_part(c, sort, filter, *limit)?;
        }
        WidgetKind::Markdown { body } => {
            if body.is_empty() {
                return Err(bad(format!("text widget `{}` is empty", w.id)));
            }
            check_labels(body, MAX_MARKDOWN, "a text widget")?;
        }
        WidgetKind::Links { links } => {
            if links.is_empty() || links.len() > MAX_LINKS {
                return Err(bad(format!("links widget `{}` has 1 to {MAX_LINKS} links", w.id)));
            }
            for l in links {
                check_labels(&l.label, MAX_LABEL, "a link label")?;
                check_icon(&l.icon)?;
                check_target(&l.target, p)?;
            }
        }
    }
    Ok(())
}

fn check_list_part(c: &Collection, sort: &Option<String>, filter: &Option<Value>, limit: u32) -> CoreResult<()> {
    check_sort(c, sort)?;
    if let Some(f) = filter {
        check_filter(c, f)?;
    }
    if !(1..=50).contains(&limit) {
        return Err(bad("a widget lists 1 to 50 items"));
    }
    Ok(())
}

/// Checks a whole panel against the catalog. `roles` are the app roles that
/// exist; `None` skips that check (a role deleted later simply never matches).
pub fn check(p: &Panel, catalog: &Catalog, roles: Option<&BTreeSet<String>>) -> CoreResult<()> {
    if serde_json::to_string(p).map_or(true, |s| s.len() > MAX_SIZE) {
        return Err(bad("the panel is too large"));
    }
    check_labels(&p.title, MAX_LABEL, "the title")?;
    check_roles(&p.roles, roles)?;
    check_color(&p.color)?;
    if p.resources.len() > MAX_RESOURCES {
        return Err(bad(format!("at most {MAX_RESOURCES} resources")));
    }
    if p.dashboards.len() > MAX_DASHBOARDS {
        return Err(bad(format!("at most {MAX_DASHBOARDS} dashboards")));
    }
    let mut keys = BTreeSet::new();
    for r in &p.resources {
        unique_key(&mut keys, &r.key, "resource")?;
        check_resource(r, catalog, roles)?;
    }
    let mut keys = BTreeSet::new();
    for d in &p.dashboards {
        unique_key(&mut keys, &d.key, "dashboard")?;
        check_labels(&d.label, MAX_LABEL, "a dashboard label")?;
        check_icon(&d.icon)?;
        check_roles(&d.roles, roles)?;
        if d.widgets.len() > MAX_WIDGETS {
            return Err(bad(format!("at most {MAX_WIDGETS} widgets on a dashboard")));
        }
        let mut ids = BTreeSet::new();
        for w in &d.widgets {
            unique_key(&mut ids, &w.id, "widget")?;
            check_widget(w, p, catalog, roles)?;
        }
    }
    if p.navigation.len() > MAX_NAV_GROUPS {
        return Err(bad(format!("at most {MAX_NAV_GROUPS} navigation groups")));
    }
    if p.navigation.iter().map(|g| g.items.len()).sum::<usize>() > MAX_NAV_ITEMS {
        return Err(bad(format!("at most {MAX_NAV_ITEMS} navigation items")));
    }
    for g in &p.navigation {
        check_labels(&g.label, MAX_LABEL, "a group label")?;
        check_icon(&g.icon)?;
        for i in &g.items {
            check_target(&i.target, p)?;
            check_labels(&i.label, MAX_LABEL, "a navigation label")?;
            check_icon(&i.icon)?;
            check_roles(&i.roles, roles)?;
        }
    }
    if let Some(t) = &p.home {
        check_target(t, p)?;
    }
    Ok(())
}

// ---- following the data model -----------------------------------------------

fn swap(s: &mut String, from: &str, to: &str) {
    if s == from {
        *s = to.to_owned();
    }
}

fn swap_sort(s: &mut String, from: &str, to: &str) {
    let desc = s.starts_with('-');
    if s.trim_start_matches('-') == from {
        *s = if desc { format!("-{to}") } else { to.to_owned() };
    }
}

fn rename_filter(f: &mut Option<Value>, from: &str, to: &str) {
    if let Some(v) = f.as_ref() {
        *f = map_fields(v, &|k| Some(if k == from { to.to_owned() } else { k.to_owned() }));
    }
}

/// Points every reference to a renamed field of `collection` at its new name.
pub fn follow_rename(p: &mut Panel, collection: &str, from: &str, to: &str) {
    let on: BTreeSet<String> = p
        .resources
        .iter()
        .filter(|r| r.collection == collection)
        .map(|r| r.key.clone())
        .collect();
    for r in p.resources.iter_mut().filter(|r| r.collection == collection) {
        let l = &mut r.list;
        l.columns.iter_mut().for_each(|c| swap(&mut c.field, from, to));
        l.sort.iter_mut().for_each(|s| swap_sort(s, from, to));
        l.search
            .iter_mut()
            .chain(l.filters.iter_mut())
            .for_each(|s| swap(s, from, to));
        rename_filter(&mut l.filter, from, to);
        l.tabs.iter_mut().for_each(|t| rename_filter(&mut t.filter, from, to));
        for t in &mut r.form.tabs {
            for f in t.sections.iter_mut().flat_map(|s| s.fields.iter_mut()) {
                swap(&mut f.field, from, to);
                if let Some(w) = &mut f.when {
                    swap(&mut w.field, from, to);
                }
            }
        }
    }
    for w in p.dashboards.iter_mut().flat_map(|d| d.widgets.iter_mut()) {
        match &mut w.kind {
            WidgetKind::Stat { query, .. } | WidgetKind::Chart { query, .. } if query.collection == collection => {
                query
                    .field
                    .iter_mut()
                    .chain(query.group_by.iter_mut())
                    .for_each(|s| swap(s, from, to));
                rename_filter(&mut query.filter, from, to);
            }
            WidgetKind::Table {
                resource,
                columns,
                sort,
                filter,
                ..
            } if on.contains(resource) => {
                columns.iter_mut().for_each(|c| swap(c, from, to));
                sort.iter_mut().for_each(|s| swap_sort(s, from, to));
                rename_filter(filter, from, to);
            }
            WidgetKind::List {
                resource,
                title,
                subtitle,
                sort,
                filter,
                ..
            } if on.contains(resource) => {
                swap(title, from, to);
                subtitle.iter_mut().for_each(|s| swap(s, from, to));
                sort.iter_mut().for_each(|s| swap_sort(s, from, to));
                rename_filter(filter, from, to);
            }
            _ => {}
        }
    }
}

fn keep_filter(c: &Collection, f: &mut Option<Value>) {
    if let Some(v) = f.as_ref() {
        *f = map_fields(v, &|k| filterable(c, k).then(|| k.to_owned()));
    }
    if f.as_ref().is_some_and(|v| check_filter(c, v).is_err()) {
        *f = None;
    }
}

fn reconcile_resource(r: &mut Resource, c: &Collection) {
    let l = &mut r.list;
    l.columns.retain(|col| shown(c, &col.field).is_ok());
    for col in &mut l.columns {
        if !display_fits(c, col) {
            col.display = Display::Auto;
        }
    }
    if l.sort.as_ref().is_some_and(|s| !sortable(c, s)) {
        l.sort = None;
    }
    l.search.retain(|s| searchable(c, s));
    l.filters.retain(|s| quick_filter(c, s));
    keep_filter(c, &mut l.filter);
    l.tabs.iter_mut().for_each(|t| keep_filter(c, &mut t.filter));
    for t in &mut r.form.tabs {
        for s in &mut t.sections {
            s.fields.retain(|f| c.find_field(&f.field).is_some());
        }
        t.sections.retain(|s| !s.fields.is_empty());
    }
    r.form.tabs.retain(|t| !t.sections.is_empty());
    let names: Vec<String> = form_fields(&r.form).map(|f| f.field.clone()).collect();
    for t in &mut r.form.tabs {
        for f in t.sections.iter_mut().flat_map(|s| s.fields.iter_mut()) {
            if f.when.as_ref().is_some_and(|w| !names.contains(&w.field)) {
                f.when = None;
            }
        }
    }
}

fn target_ok(t: &Target, resources: &BTreeSet<String>, dashboards: &BTreeSet<String>) -> bool {
    match t {
        Target::Resource { key } => resources.contains(key),
        Target::Dashboard { key } => dashboards.contains(key),
        Target::Url { .. } => true,
    }
}

/// Drops whatever no longer fits the catalog: resources of dropped
/// collections, missing fields, widgets that no longer run, and links to
/// what was dropped. A resource left without columns or form falls back to
/// the automatic ones.
pub fn reconcile(p: &mut Panel, catalog: &Catalog) {
    p.resources.retain(|r| user_collection(catalog, &r.collection).is_ok());
    for r in &mut p.resources {
        if let Some(c) = catalog.get(&r.collection) {
            reconcile_resource(r, c);
        }
    }
    let collections: BTreeMap<String, String> = p
        .resources
        .iter()
        .map(|r| (r.key.clone(), r.collection.clone()))
        .collect();
    let resources: BTreeSet<String> = collections.keys().cloned().collect();
    let dashboards: BTreeSet<String> = p.dashboards.iter().map(|d| d.key.clone()).collect();
    for d in &mut p.dashboards {
        d.widgets
            .retain_mut(|w| reconcile_widget(w, catalog, &collections, &resources, &dashboards));
    }
    for g in &mut p.navigation {
        g.items.retain(|i| target_ok(&i.target, &resources, &dashboards));
    }
    p.navigation.retain(|g| !g.items.is_empty());
    if p.home.as_ref().is_some_and(|t| !target_ok(t, &resources, &dashboards)) {
        p.home = None;
    }
}

fn reconcile_widget(
    w: &mut Widget,
    catalog: &Catalog,
    collections: &BTreeMap<String, String>,
    resources: &BTreeSet<String>,
    dashboards: &BTreeSet<String>,
) -> bool {
    let of = |key: &str| collections.get(key).and_then(|n| catalog.get(n));
    match &mut w.kind {
        WidgetKind::Stat { query, trend, link, .. } => {
            let Ok(c) = user_collection(catalog, &query.collection) else {
                return false;
            };
            keep_filter(c, &mut query.filter);
            if link.as_ref().is_some_and(|t| !target_ok(t, resources, dashboards)) {
                *link = None;
            }
            if trend.is_some_and(|t| {
                check_query(
                    catalog,
                    &WidgetQuery {
                        time_bucket: Some(t),
                        ..query.clone()
                    },
                )
                .is_err()
            }) {
                *trend = None;
            }
            check_query(catalog, query).is_ok()
        }
        WidgetKind::Chart { query, .. } => {
            let Ok(c) = user_collection(catalog, &query.collection) else {
                return false;
            };
            keep_filter(c, &mut query.filter);
            check_query(catalog, query).is_ok()
        }
        WidgetKind::Table {
            resource,
            columns,
            sort,
            filter,
            ..
        } => {
            let Some(c) = of(resource) else { return false };
            columns.retain(|col| shown(c, col).is_ok());
            if sort.as_ref().is_some_and(|s| !sortable(c, s)) {
                *sort = None;
            }
            keep_filter(c, filter);
            !columns.is_empty()
        }
        WidgetKind::List {
            resource,
            title,
            subtitle,
            sort,
            filter,
            ..
        } => {
            let Some(c) = of(resource) else { return false };
            if subtitle.as_ref().is_some_and(|s| shown(c, s).is_err()) {
                *subtitle = None;
            }
            if sort.as_ref().is_some_and(|s| !sortable(c, s)) {
                *sort = None;
            }
            keep_filter(c, filter);
            shown(c, title).is_ok()
        }
        WidgetKind::Markdown { .. } => true,
        WidgetKind::Links { links } => {
            links.retain(|l| target_ok(&l.target, resources, dashboards));
            !links.is_empty()
        }
    }
}

// ---- what one viewer sees ---------------------------------------------------

/// What a viewer's policies allow on one collection. For each action, `None`
/// means not at all, `Some(None)` every field, `Some(Some(list))` those fields.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Grant {
    pub read: Option<Option<Vec<String>>>,
    pub create: Option<Option<Vec<String>>>,
    pub update: Option<Option<Vec<String>>>,
    pub delete: bool,
}

fn allows(set: &Option<Option<Vec<String>>>, field: &str) -> bool {
    match set {
        None => false,
        Some(None) => true,
        Some(Some(list)) => list.iter().any(|f| f == field),
    }
}

impl Grant {
    pub fn reads(&self, field: &str) -> bool {
        allows(&self.read, field)
    }

    /// The system columns the viewer may read; a policy with a field list
    /// grants `id` only when it names it.
    pub fn readable_system(&self) -> Vec<&'static str> {
        SYSTEM_COLUMNS.into_iter().filter(|f| self.reads(f)).collect()
    }
}

/// Whether a list of roles lets the viewer in (empty: everyone).
fn for_roles(list: &[String], viewer: &[String]) -> bool {
    list.is_empty() || list.iter().any(|r| viewer.contains(r))
}

/// Whether a viewer may enter the panel: their policies grant panel access
/// and, when the panel lists roles, their role (or one it inherits from) is
/// listed. `viewer_roles` is the role followed by its ancestors.
pub fn may_enter(p: &Panel, viewer_roles: &[String], panel_access: bool) -> bool {
    panel_access && for_roles(&p.roles, viewer_roles)
}

fn query_readable(q: &WidgetQuery, grants: &BTreeMap<String, Grant>, catalog: &Catalog) -> bool {
    let Some(g) = grants.get(&q.collection).filter(|g| g.read.is_some()) else {
        return false;
    };
    let mut fields: Vec<String> = q.field.iter().chain(q.group_by.iter()).cloned().collect();
    if let Some(f) = &q.filter {
        filter_fields(f, &mut fields);
    }
    // A time series without a date field groups by `created_at`.
    let dated = q.field.as_deref().is_some_and(|f| {
        catalog
            .get(&q.collection)
            .and_then(|c| c.find_field(f))
            .is_some_and(|f| matches!(f.kind, FieldType::Date | FieldType::DateTime))
    });
    if q.time_bucket.is_some() && !dated {
        fields.push("created_at".into());
    }
    fields.iter().all(|f| g.reads(f))
}

fn read_filter(g: &Grant, f: &mut Option<Value>) {
    if let Some(v) = f.as_ref() {
        *f = map_fields(v, &|k| g.reads(k).then(|| k.to_owned()));
    }
}

/// The panel as one viewer sees it: only resources, fields, widgets and
/// links their roles and policies allow, with the actions cut to what their
/// policies grant and no role names. Nothing in the result names a field or
/// collection the viewer may not read.
pub fn for_viewer(p: &Panel, catalog: &Catalog, grants: &BTreeMap<String, Grant>, viewer_roles: &[String]) -> Panel {
    let none = Grant::default();
    let mut out = Panel {
        title: p.title.clone(),
        color: p.color.clone(),
        ..Panel::default()
    };
    for r in &p.resources {
        let g = grants.get(&r.collection).unwrap_or(&none);
        if !for_roles(&r.roles, viewer_roles) || g.read.is_none() || !catalog.contains_key(&r.collection) {
            continue;
        }
        let mut r = r.clone();
        r.roles.clear();
        r.actions.create &= g.create.is_some();
        // Opening an item needs its id.
        r.actions.update &= g.update.is_some() && g.reads("id");
        r.actions.delete &= g.delete && g.reads("id");
        let l = &mut r.list;
        l.columns.retain(|c| g.reads(&c.field));
        if l.sort.as_ref().is_some_and(|s| !g.reads(s.trim_start_matches('-'))) {
            l.sort = None;
        }
        l.search.retain(|s| g.reads(s));
        l.filters.retain(|s| g.reads(s));
        read_filter(g, &mut l.filter);
        l.tabs.iter_mut().for_each(|t| read_filter(g, &mut t.filter));
        for t in &mut r.form.tabs {
            for s in &mut t.sections {
                s.fields.retain(|f| g.reads(&f.field));
                for f in &mut s.fields {
                    f.locked = !allows(&g.update, &f.field);
                    f.hidden_on_create |= !allows(&g.create, &f.field);
                    if f.when.as_ref().is_some_and(|w| !g.reads(&w.field)) {
                        f.when = None;
                    }
                }
            }
            t.sections.retain(|s| !s.fields.is_empty());
        }
        r.form.tabs.retain(|t| !t.sections.is_empty());
        out.resources.push(r);
    }
    let resources: BTreeMap<String, String> = out
        .resources
        .iter()
        .map(|r| (r.key.clone(), r.collection.clone()))
        .collect();
    let keys: BTreeSet<String> = resources.keys().cloned().collect();
    let dashboards: BTreeSet<String> = p
        .dashboards
        .iter()
        .filter(|d| for_roles(&d.roles, viewer_roles))
        .map(|d| d.key.clone())
        .collect();
    for d in p.dashboards.iter().filter(|d| dashboards.contains(&d.key)) {
        let mut d = d.clone();
        d.roles.clear();
        d.widgets.retain_mut(|w| {
            if !for_roles(&w.roles, viewer_roles) {
                return false;
            }
            w.roles.clear();
            let grant = |key: &str| resources.get(key).and_then(|c| grants.get(c)).unwrap_or(&none);
            match &mut w.kind {
                WidgetKind::Stat { query, trend, link, .. } => {
                    if link.as_ref().is_some_and(|t| !target_ok(t, &keys, &dashboards)) {
                        *link = None;
                    }
                    if trend.is_some_and(|t| {
                        !query_readable(
                            &WidgetQuery {
                                time_bucket: Some(t),
                                ..query.clone()
                            },
                            grants,
                            catalog,
                        )
                    }) {
                        *trend = None;
                    }
                    query_readable(query, grants, catalog)
                }
                WidgetKind::Chart { query, .. } => query_readable(query, grants, catalog),
                WidgetKind::Table {
                    resource,
                    columns,
                    sort,
                    filter,
                    ..
                } => {
                    let g = grant(resource);
                    columns.retain(|c| g.reads(c));
                    if sort.as_ref().is_some_and(|s| !g.reads(s.trim_start_matches('-'))) {
                        *sort = None;
                    }
                    read_filter(g, filter);
                    keys.contains(resource) && !columns.is_empty()
                }
                WidgetKind::List {
                    resource,
                    title,
                    subtitle,
                    sort,
                    filter,
                    ..
                } => {
                    let g = grant(resource);
                    if subtitle.as_ref().is_some_and(|s| !g.reads(s)) {
                        *subtitle = None;
                    }
                    if sort.as_ref().is_some_and(|s| !g.reads(s.trim_start_matches('-'))) {
                        *sort = None;
                    }
                    read_filter(g, filter);
                    keys.contains(resource) && g.reads(title)
                }
                WidgetKind::Markdown { .. } => true,
                WidgetKind::Links { links } => {
                    links.retain(|l| target_ok(&l.target, &keys, &dashboards));
                    !links.is_empty()
                }
            }
        });
        out.dashboards.push(d);
    }
    for g in &p.navigation {
        let items: Vec<NavItem> = g
            .items
            .iter()
            .filter(|i| for_roles(&i.roles, viewer_roles) && target_ok(&i.target, &keys, &dashboards))
            .map(|i| NavItem {
                roles: Vec::new(),
                ..i.clone()
            })
            .collect();
        if !items.is_empty() {
            out.navigation.push(NavGroup { items, ..g.clone() });
        }
    }
    out.home = p.home.clone().filter(|t| target_ok(t, &keys, &dashboards));
    out
}

/// Definitions the viewer's panel needs: the collections of its resources and
/// the readable collections their readable relation fields point at (pickers
/// and displays), each cut to the fields the viewer may read.
pub fn visible_collections(
    viewer_panel: &Panel,
    catalog: &Catalog,
    grants: &BTreeMap<String, Grant>,
) -> Vec<Collection> {
    let readable = |name: &str| grants.get(name).is_some_and(|g| g.read.is_some());
    let mut names: BTreeSet<String> = BTreeSet::new();
    for r in &viewer_panel.resources {
        let (Some(c), Some(g)) = (catalog.get(&r.collection), grants.get(&r.collection)) else {
            continue;
        };
        names.insert(r.collection.clone());
        for f in c.fields.iter().filter(|f| g.reads(f.name.as_str())) {
            if let Some(rel) = &f.relation {
                let target = rel.related().as_str();
                if readable(target) && catalog.contains_key(target) {
                    names.insert(target.to_owned());
                }
            }
        }
    }
    names
        .into_iter()
        .filter_map(|n| {
            let g = grants.get(&n)?;
            let mut c = catalog.get(&n)?.clone();
            c.fields.retain(|f| g.reads(f.name.as_str()));
            if let Some(l) = c.meta.layout.take() {
                c.meta.layout = crate::layout::reconciled(&c, l);
            }
            // Defaults may name fields this viewer cannot read.
            crate::layout::reconcile_presentation(&mut c);
            Some(c)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn catalog() -> Catalog {
        let orders: Collection = serde_json::from_value(json!({
            "name": "orders",
            "fields": [
                {"name": "number", "type": "string"},
                {"name": "status", "type": "string", "rules": {"choices": ["new", "paid", "shipped"]}},
                {"name": "total", "type": "decimal"},
                {"name": "cost", "type": "decimal", "nullable": true},
                {"name": "notes", "type": "text", "nullable": true},
                {"name": "due", "type": "date", "nullable": true},
                {"name": "receipt", "type": "big_integer", "nullable": true, "relation": {"kind": "m2o", "collection": "majan_files"}},
                {"name": "customer", "type": "big_integer", "nullable": true, "relation": {"kind": "m2o", "collection": "customers"}},
                {"name": "tags", "type": "alias", "relation": {"kind": "m2m", "collection": "tags"}}
            ]
        }))
        .unwrap();
        let customers: Collection = serde_json::from_value(json!({
            "name": "customers",
            "fields": [{"name": "name", "type": "string"}, {"name": "phone", "type": "string", "nullable": true}]
        }))
        .unwrap();
        let tags: Collection =
            serde_json::from_value(json!({"name": "tags", "fields": [{"name": "label", "type": "string"}]})).unwrap();
        [orders, customers, tags]
            .into_iter()
            .map(|c| (c.name.to_string(), c))
            .chain(std::iter::once((FILES.to_owned(), crate::schema::files_collection())))
            .collect()
    }

    fn panel() -> Panel {
        serde_json::from_value(json!({
            "title": {"ar": "المتجر", "en": "Store"},
            "roles": ["staff"],
            "color": "#0f766e",
            "home": {"type": "dashboard", "key": "main"},
            "navigation": [
                {"label": {"en": "Sales"}, "items": [
                    {"target": {"type": "dashboard", "key": "main"}},
                    {"target": {"type": "resource", "key": "orders"}},
                    {"target": {"type": "resource", "key": "customers"}, "roles": ["manager"]},
                    {"target": {"type": "url", "url": "https://example.com/help"}}
                ]}
            ],
            "resources": [
                {"key": "orders", "collection": "orders", "icon": "shopping-cart",
                 "list": {
                    "columns": [{"field": "number"}, {"field": "status", "display": "badge"}, {"field": "total"},
                                {"field": "cost"}, {"field": "receipt", "display": "image"}, {"field": "created_at", "display": "relative"}],
                    "sort": "-created_at", "search": ["number", "notes"], "filters": ["status", "customer", "due"],
                    "per_page": 25, "filter": {"status": {"_neq": "archived"}},
                    "tabs": [{"key": "paid", "label": {"en": "Paid"}, "filter": {"status": {"_eq": "paid"}}}]
                 },
                 "form": {"tabs": [
                    {"label": {"en": "Main"}, "sections": [
                        {"label": {"en": "Order"}, "columns": 2, "fields": [
                            {"field": "number", "span": 1, "readonly": true},
                            {"field": "status", "span": 1},
                            {"field": "total"},
                            {"field": "cost", "hidden_on_create": true},
                            {"field": "due", "when": {"field": "status", "op": "eq", "value": "paid"}}
                        ]}
                    ]},
                    {"label": {"en": "More"}, "sections": [
                        {"fields": [{"field": "customer"}, {"field": "tags"}, {"field": "receipt"}, {"field": "notes", "hint": {"en": "Internal"}}]}
                    ]}
                 ]}
                },
                {"key": "customers", "collection": "customers", "actions": {"delete": false}}
            ],
            "dashboards": [
                {"key": "main", "label": {"en": "Overview"}, "widgets": [
                    {"id": "count", "span": 3, "kind": {"type": "stat", "query": {"collection": "orders", "aggregate": "count"}, "trend": "day",
                        "tone": "success", "link": {"type": "resource", "key": "orders"}}},
                    {"id": "revenue", "span": 3, "kind": {"type": "stat", "query": {"collection": "orders", "aggregate": "sum", "field": "total"}, "suffix": "SAR"}},
                    {"id": "margin", "span": 3, "kind": {"type": "stat", "query": {"collection": "orders", "aggregate": "sum", "field": "cost"}}},
                    {"id": "by_status", "span": 6, "rows": 2, "kind": {"type": "chart", "chart": "pie",
                        "query": {"collection": "orders", "aggregate": "count", "group_by": "status"}}},
                    {"id": "monthly", "span": 6, "rows": 2, "kind": {"type": "chart", "chart": "area",
                        "query": {"collection": "orders", "aggregate": "sum", "field": "total", "time_bucket": "month"}}},
                    {"id": "latest", "span": 8, "kind": {"type": "table", "resource": "orders", "columns": ["number", "total", "cost"], "sort": "-created_at"}},
                    {"id": "people", "span": 4, "kind": {"type": "list", "resource": "customers", "title": "name", "subtitle": "phone"}},
                    {"id": "intro", "span": 12, "kind": {"type": "markdown", "body": {"en": "**Welcome**"}}},
                    {"id": "go", "span": 4, "kind": {"type": "links", "links": [
                        {"label": {"en": "Orders"}, "target": {"type": "resource", "key": "orders"}},
                        {"label": {"en": "Help"}, "target": {"type": "url", "url": "/help"}}
                    ]}}
                ]}
            ]
        }))
        .unwrap()
    }

    fn roles() -> BTreeSet<String> {
        ["staff", "manager"].into_iter().map(String::from).collect()
    }

    #[test]
    fn accepts_a_full_panel_and_a_bare_one() {
        check(&panel(), &catalog(), Some(&roles())).unwrap();
        let bare: Panel = serde_json::from_value(json!({"resources": [{"key": "o", "collection": "orders"}]})).unwrap();
        check(&bare, &catalog(), Some(&roles())).unwrap();
        check(&Panel::default(), &catalog(), None).unwrap();
        // Round trip keeps everything.
        let again: Panel = serde_json::from_value(serde_json::to_value(panel()).unwrap()).unwrap();
        assert_eq!(again, panel());
    }

    fn refused(edit: impl FnOnce(&mut Value)) -> bool {
        let mut v = serde_json::to_value(panel()).unwrap();
        edit(&mut v);
        match serde_json::from_value::<Panel>(v) {
            Ok(p) => check(&p, &catalog(), Some(&roles())).is_err(),
            Err(_) => true,
        }
    }

    #[test]
    fn refuses_what_does_not_fit() {
        type Edit = Box<dyn FnOnce(&mut Value)>;
        let cases: Vec<Edit> = vec![
            Box::new(|v| v["roles"] = json!(["ghost"])),
            Box::new(|v| v["color"] = json!("red")),
            Box::new(|v| v["surprise"] = json!(1)),
            Box::new(|v| v["resources"][0]["collection"] = json!("majan_files")),
            Box::new(|v| v["resources"][0]["collection"] = json!("nope")),
            Box::new(|v| v["resources"][1]["key"] = json!("orders")),
            Box::new(|v| v["resources"][0]["key"] = json!("Bad Key")),
            Box::new(|v| v["resources"][0]["list"]["columns"][0]["field"] = json!("nope")),
            Box::new(|v| v["resources"][0]["list"]["columns"][1]["display"] = json!("image")),
            Box::new(|v| v["resources"][0]["list"]["columns"][2]["display"] = json!("relative")),
            Box::new(|v| v["resources"][0]["list"]["sort"] = json!("tags")),
            Box::new(|v| v["resources"][0]["list"]["search"] = json!(["total"])),
            Box::new(|v| v["resources"][0]["list"]["filters"] = json!(["tags"])),
            Box::new(|v| v["resources"][0]["list"]["per_page"] = json!(1000)),
            Box::new(|v| v["resources"][0]["list"]["filter"] = json!({"secret": {"_eq": 1}})),
            Box::new(|v| v["resources"][0]["list"]["tabs"][0]["filter"] = json!({"status": {"_bogus": 1}})),
            Box::new(|v| v["resources"][0]["form"]["tabs"][0]["sections"][0]["fields"][0]["field"] = json!("nope")),
            Box::new(|v| v["resources"][0]["form"]["tabs"][1]["sections"][0]["fields"][0]["field"] = json!("number")),
            Box::new(|v| v["resources"][0]["form"]["tabs"][0]["sections"][0]["fields"][0]["span"] = json!(3)),
            Box::new(|v| v["resources"][0]["form"]["tabs"][0]["sections"][0]["columns"] = json!(5)),
            Box::new(|v| {
                v["resources"][0]["form"]["tabs"][0]["sections"][0]["fields"][4]["when"]["field"] = json!("ghost")
            }),
            Box::new(|v| {
                v["resources"][0]["form"]["tabs"][0]["sections"][0]["fields"][4]["when"] =
                    json!({"field": "status", "op": "in", "value": "paid"})
            }),
            Box::new(|v| v["resources"][0]["form"]["tabs"][0]["sections"][0]["fields"][4]["locked"] = json!(true)),
            Box::new(|v| v["dashboards"][0]["widgets"][1]["kind"]["query"]["field"] = json!("number")),
            Box::new(|v| v["dashboards"][0]["widgets"][0]["kind"]["query"]["group_by"] = json!("status")),
            Box::new(|v| v["dashboards"][0]["widgets"][3]["kind"]["query"]["group_by"] = Value::Null),
            Box::new(|v| v["dashboards"][0]["widgets"][3]["kind"]["query"]["collection"] = json!("majan_files")),
            Box::new(|v| v["dashboards"][0]["widgets"][5]["kind"]["resource"] = json!("ghost")),
            Box::new(|v| v["dashboards"][0]["widgets"][5]["kind"]["columns"] = json!(["ghost"])),
            Box::new(|v| v["dashboards"][0]["widgets"][5]["kind"]["limit"] = json!(0)),
            Box::new(|v| v["dashboards"][0]["widgets"][6]["kind"]["title"] = json!("ghost")),
            Box::new(|v| v["dashboards"][0]["widgets"][1]["id"] = json!("count")),
            Box::new(|v| v["dashboards"][0]["widgets"][0]["span"] = json!(13)),
            Box::new(|v| v["dashboards"][0]["widgets"][7]["kind"]["body"] = json!({})),
            Box::new(|v| {
                v["dashboards"][0]["widgets"][8]["kind"]["links"][1]["target"]["url"] = json!("javascript:alert(1)")
            }),
            Box::new(|v| {
                v["dashboards"][0]["widgets"][8]["kind"]["links"][1]["target"]["url"] = json!("//evil.example")
            }),
            Box::new(|v| v["navigation"][0]["items"][1]["target"]["key"] = json!("ghost")),
            Box::new(|v| v["home"] = json!({"type": "dashboard", "key": "ghost"})),
            Box::new(|v| v["resources"][0]["icon"] = json!("<svg>")),
        ];
        for (i, case) in cases.into_iter().enumerate() {
            assert!(refused(case), "case {i} was accepted");
        }
    }

    #[test]
    fn renames_are_followed_everywhere() {
        let mut p = panel();
        follow_rename(&mut p, "orders", "status", "state");
        follow_rename(&mut p, "orders", "created_at", "created_at");
        follow_rename(&mut p, "orders", "total", "amount");
        let mut c = catalog();
        let o = c.get_mut("orders").unwrap();
        for f in &mut o.fields {
            if f.name.as_str() == "status" {
                f.name = Ident::parse("state").unwrap();
            }
            if f.name.as_str() == "total" {
                f.name = Ident::parse("amount").unwrap();
            }
        }
        check(&p, &c, Some(&roles())).unwrap();
        let text = serde_json::to_string(&p).unwrap();
        assert!(!text.contains("\"status\"") && !text.contains("\"total\""), "{text}");
        assert!(text.contains("\"state\"") && text.contains("\"amount\""));
        // Another collection's field of the same name is left alone.
        let mut q = panel();
        follow_rename(&mut q, "customers", "status", "state");
        assert_eq!(q, panel());
    }

    #[test]
    fn reconcile_after_field_and_collection_deletes() {
        let mut c = catalog();
        c.get_mut("orders")
            .unwrap()
            .fields
            .retain(|f| !matches!(f.name.as_str(), "status" | "receipt" | "total"));
        let mut p = panel();
        reconcile(&mut p, &c);
        check(&p, &c, Some(&roles())).unwrap();
        let orders = &p.resources[0];
        assert!(
            orders
                .list
                .columns
                .iter()
                .all(|c| !matches!(c.field.as_str(), "status" | "receipt" | "total"))
        );
        assert!(orders.list.tabs[0].filter.is_none(), "the tab filter on status went");
        assert!(orders.list.filter.is_none());
        let due = form_fields(&orders.form).find(|f| f.field == "due").unwrap();
        assert!(due.when.is_none(), "the condition on a deleted field went");
        let ids: Vec<&str> = p.dashboards[0].widgets.iter().map(|w| w.id.as_str()).collect();
        assert!(
            !ids.contains(&"revenue") && !ids.contains(&"by_status") && !ids.contains(&"monthly"),
            "{ids:?}"
        );
        assert!(ids.contains(&"count") && ids.contains(&"latest"));

        // The customers collection is dropped: its resource, nav item and list widget go.
        c.remove("customers");
        reconcile(&mut p, &c);
        check(&p, &c, Some(&roles())).unwrap();
        assert!(p.resources.iter().all(|r| r.key != "customers"));
        assert!(p.dashboards[0].widgets.iter().all(|w| w.id != "people"));
        assert_eq!(p.navigation[0].items.len(), 3);

        // Then orders: everything that pointed at it goes, home included.
        c.remove("orders");
        reconcile(&mut p, &c);
        check(&p, &c, Some(&roles())).unwrap();
        assert!(p.resources.is_empty());
        let ids: Vec<&str> = p.dashboards[0].widgets.iter().map(|w| w.id.as_str()).collect();
        assert_eq!(ids, ["intro", "go"]);
        assert_eq!(p.home, Some(Target::Dashboard { key: "main".into() }));
    }

    fn grants(cost: bool, customers: bool) -> BTreeMap<String, Grant> {
        let mut fields: Vec<String> = [
            "id",
            "number",
            "status",
            "total",
            "notes",
            "due",
            "receipt",
            "customer",
            "tags",
            "created_at",
        ]
        .map(String::from)
        .to_vec();
        if cost {
            fields.push("cost".into());
        }
        let mut g = BTreeMap::new();
        g.insert(
            "orders".to_owned(),
            Grant {
                read: Some(Some(fields)),
                create: Some(Some(vec!["status".into(), "total".into()])),
                update: Some(Some(vec!["status".into()])),
                delete: false,
            },
        );
        if customers {
            g.insert(
                "customers".to_owned(),
                Grant {
                    read: Some(None),
                    ..Grant::default()
                },
            );
        }
        g.insert(
            FILES.to_owned(),
            Grant {
                read: Some(None),
                ..Grant::default()
            },
        );
        g
    }

    #[test]
    fn a_viewer_sees_only_what_they_may_read() {
        let p = panel();
        let staff = vec!["staff".to_owned()];
        let v = for_viewer(&p, &catalog(), &grants(false, false), &staff);
        let text = serde_json::to_string(&v).unwrap();
        for hidden in ["cost", "customers", "margin", "people", "manager", "staff"] {
            assert!(!text.contains(&format!("\"{hidden}\"")), "`{hidden}` leaked: {text}");
        }
        let orders = &v.resources[0];
        assert_eq!(
            orders.actions,
            Actions {
                create: true,
                update: true,
                delete: false
            }
        );
        // Without `id` an item cannot be opened, so it cannot be edited either.
        let mut no_id = grants(false, false);
        if let Some(Some(list)) = &mut no_id.get_mut("orders").unwrap().read {
            list.retain(|f| f != "id");
        }
        let blind = for_viewer(&p, &catalog(), &no_id, &staff);
        assert_eq!(
            blind.resources[0].actions,
            Actions {
                create: true,
                update: false,
                delete: false
            }
        );
        assert_eq!(no_id["orders"].readable_system(), vec!["created_at"]);
        let f = |name: &str| form_fields(&orders.form).find(|f| f.field == name).unwrap().clone();
        assert!(!f("status").locked && f("total").locked && f("notes").hidden_on_create);
        assert_eq!(v.navigation[0].items.len(), 3, "the customers item is for managers");
        let cols = visible_collections(&v, &catalog(), &grants(false, false));
        let names: Vec<&str> = cols.iter().map(|c| c.name.as_str()).collect();
        assert_eq!(names, ["majan_files", "orders"]);
        assert!(cols[1].find_field("cost").is_none());

        // A manager who may read cost and customers sees them.
        let manager = vec!["manager".to_owned(), "staff".to_owned()];
        let v = for_viewer(&p, &catalog(), &grants(true, true), &manager);
        assert_eq!(v.resources.len(), 2);
        assert!(v.dashboards[0].widgets.iter().any(|w| w.id == "margin"));
        assert_eq!(v.navigation[0].items.len(), 4);
        let names: Vec<String> = visible_collections(&v, &catalog(), &grants(true, true))
            .into_iter()
            .map(|c| c.name.to_string())
            .collect();
        assert_eq!(names, ["customers", "majan_files", "orders"]);

        // No read at all: nothing but the text widget.
        let v = for_viewer(&p, &catalog(), &BTreeMap::new(), &staff);
        assert!(v.resources.is_empty() && v.navigation.len() == 1 && v.home.is_some());
        let ids: Vec<&str> = v.dashboards[0].widgets.iter().map(|w| w.id.as_str()).collect();
        assert_eq!(ids, ["intro", "go"]);
    }

    #[test]
    fn visible_collections_cut_presentation_defaults_to_readable_fields() {
        let mut cat = catalog();
        let view = json!({"columns": ["number", "cost", "total"], "form": ["cost", "status"], "display": ["cost", "number"]});
        cat.get_mut("orders").unwrap().meta.presentation =
            Some(serde_json::from_value(json!({"staff": view.clone(), "app": view})).unwrap());
        let staff = vec!["staff".to_owned()];
        let v = for_viewer(&panel(), &cat, &grants(false, false), &staff);
        let cols = visible_collections(&v, &cat, &grants(false, false));
        let orders = cols.iter().find(|c| c.name.as_str() == "orders").unwrap();
        let app = orders.meta.presentation.as_ref().and_then(|p| p.app.as_ref()).unwrap();
        assert_eq!(app.columns, ["number", "total"]);
        assert_eq!(app.form, ["status"]);
        assert_eq!(app.display, ["number"]);
        // A reader of cost keeps it.
        let cols = visible_collections(&v, &cat, &grants(true, false));
        let orders = cols.iter().find(|c| c.name.as_str() == "orders").unwrap();
        let app = orders.meta.presentation.as_ref().and_then(|p| p.app.as_ref()).unwrap();
        assert_eq!(app.columns, ["number", "cost", "total"]);
    }

    #[test]
    fn entry_needs_panel_access_and_a_listed_role() {
        let p = panel();
        assert!(may_enter(&p, &["staff".into()], true));
        assert!(
            may_enter(&p, &["cashier".into(), "staff".into()], true),
            "inherits from staff"
        );
        assert!(!may_enter(&p, &["staff".into()], false));
        assert!(!may_enter(&p, &["guest".into()], true));
        let open = Panel::default();
        assert!(may_enter(&open, &["guest".into()], true));
        assert!(!may_enter(&open, &["guest".into()], false));
    }
}
