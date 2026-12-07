//! Panel extensions: field interfaces, collection layouts and modules a
//! plugin adds to the admin panel.
//!
//! A plugin manifest may carry a `panel` section. Each entry is plain
//! JavaScript that the panel runs only inside a sandboxed iframe with an
//! opaque origin (`GET /api/v1/extensions/{plugin}/{kind}/{name}`). Its CSP
//! blocks fetches, but not every way out: the frame can still navigate
//! itself, and WebRTC or DNS prefetch may reach the network, so an
//! extension is code the platform admin chose to trust, not an isolated
//! one. It talks to the panel through a message bridge the panel enforces,
//! limited to the user collections listed in `access`; those requests
//! never read or write encrypted fields. The frame address is public, so
//! a source must hold no secrets.
//!
//! The data model points at entries by name:
//! - a field: `meta.interface = "ext:<plugin>.<name>"`, with `meta.options`
//!   an object of at most [`MAX_OPTIONS_BYTES`];
//! - a collection: `meta.layout = {"type": "extension", "extension": "<plugin>.<name>", "options": {...}}`.
//!
//! This module checks the manifest and the shape of references. Whether a
//! referenced plugin is installed, enabled and has the entry is the
//! server's job ([`check_collection`] does the comparison, the server
//! supplies the lookup).

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::error::{CoreError, CoreResult};
use crate::ident::Ident;
use crate::layout::Layout;
use crate::schema::{Collection, FieldType};

/// Most entries of one kind in one plugin.
pub const MAX_ENTRIES: usize = 20;
/// Longest label text, in characters.
pub const MAX_LABEL_CHARS: usize = 80;
/// Most locales one label may hold.
pub const MAX_LABEL_LOCALES: usize = 20;
/// Most collections listed in `access.read` or `access.write`.
pub const MAX_ACCESS: usize = 50;
/// Largest total source of all panel entries of one plugin.
pub const MAX_SOURCE_BYTES: usize = 1024 * 1024;
/// Largest serialized options of a field interface or layout reference.
pub const MAX_OPTIONS_BYTES: usize = 16 * 1024;
/// Prefix of a field interface id that names an extension.
pub const INTERFACE_PREFIX: &str = "ext:";

/// Field types an extension interface may edit: every scalar type except
/// encrypted text (its plain value is never handed to third-party code).
/// Relations (`alias`) are never edited by extensions.
pub const INTERFACE_TYPES: [FieldType; 10] = [
    FieldType::String,
    FieldType::Text,
    FieldType::Integer,
    FieldType::BigInteger,
    FieldType::Decimal,
    FieldType::Boolean,
    FieldType::Date,
    FieldType::DateTime,
    FieldType::Json,
    FieldType::Uuid,
];

/// The panel section of a plugin manifest.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Panel {
    #[serde(default)]
    pub access: Access,
    #[serde(default)]
    pub interfaces: BTreeMap<String, InterfaceEntry>,
    #[serde(default)]
    pub layouts: BTreeMap<String, LayoutEntry>,
    #[serde(default)]
    pub modules: BTreeMap<String, ModuleEntry>,
}

/// Collections the extension may reach through the bridge: user
/// collections only (`majan_*` names are refused). `"*"` means every user
/// collection the signed-in admin may reach; `write` implies read.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Access {
    #[serde(default)]
    pub read: Vec<String>,
    #[serde(default)]
    pub write: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct InterfaceEntry {
    #[serde(default)]
    pub label: BTreeMap<String, String>,
    /// Field types the interface edits.
    #[serde(default)]
    pub types: Vec<FieldType>,
    pub source: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LayoutEntry {
    #[serde(default)]
    pub label: BTreeMap<String, String>,
    pub source: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ModuleEntry {
    #[serde(default)]
    pub label: BTreeMap<String, String>,
    #[serde(default)]
    pub icon: Option<String>,
    pub source: String,
}

/// The three kinds of panel entries.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    Interface,
    Layout,
    Module,
}

impl Kind {
    /// The kind as written in frame addresses (`interface`, `layout`, `module`).
    pub fn parse(s: &str) -> Option<Kind> {
        match s {
            "interface" => Some(Kind::Interface),
            "layout" => Some(Kind::Layout),
            "module" => Some(Kind::Module),
            _ => None,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Kind::Interface => "interface",
            Kind::Layout => "layout",
            Kind::Module => "module",
        }
    }
}

/// One entry, whatever its kind.
#[derive(Debug, Clone, Copy)]
pub struct Entry<'a> {
    pub kind: Kind,
    pub name: &'a str,
    pub label: &'a BTreeMap<String, String>,
    /// Interfaces only.
    pub types: &'a [FieldType],
    /// Modules only.
    pub icon: Option<&'a str>,
    pub source: &'a str,
}

fn bad<T>(m: impl std::fmt::Display) -> CoreResult<T> {
    Err(CoreError::InvalidConfig(format!("panel: {m}")))
}

/// True for an entry name: `^[a-z][a-z0-9_]{0,39}$`.
pub fn valid_name(name: &str) -> bool {
    let b = name.as_bytes();
    !b.is_empty()
        && b.len() <= 40
        && b[0].is_ascii_lowercase()
        && b.iter()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || *c == b'_')
}

/// True for a module icon: `^[a-z0-9-]{1,40}$`.
pub fn valid_icon(icon: &str) -> bool {
    !icon.is_empty()
        && icon.len() <= 40
        && icon
            .bytes()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'-')
}

fn check_label(what: &str, label: &BTreeMap<String, String>) -> CoreResult<()> {
    if label.is_empty() {
        return bad(format!("{what} needs a label in at least one locale"));
    }
    if label.len() > MAX_LABEL_LOCALES {
        return bad(format!("{what}: a label holds at most {MAX_LABEL_LOCALES} locales"));
    }
    for (locale, text) in label {
        let short =
            !locale.is_empty() && locale.len() <= 10 && locale.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-');
        if !short {
            return bad(format!("{what}: `{locale}` is not a locale code"));
        }
        if text.chars().count() > MAX_LABEL_CHARS {
            return bad(format!("{what}: a label is at most {MAX_LABEL_CHARS} characters"));
        }
    }
    Ok(())
}

fn check_access(which: &str, list: &[String]) -> CoreResult<()> {
    if list.len() > MAX_ACCESS {
        return bad(format!("access.{which} lists at most {MAX_ACCESS} collections"));
    }
    for c in list {
        if c != "*" {
            // User collections only: system (`majan_*`) and reserved names are refused.
            Ident::parse_user(c).map_err(|_| {
                CoreError::InvalidConfig(format!("panel: access.{which}: `{c}` is not a user collection"))
            })?;
        }
    }
    Ok(())
}

impl Access {
    /// True when the extension may read `collection` (`write` implies read).
    pub fn reads(&self, collection: &str) -> bool {
        self.read.iter().chain(&self.write).any(|c| c == "*" || c == collection)
    }

    pub fn writes(&self, collection: &str) -> bool {
        self.write.iter().any(|c| c == "*" || c == collection)
    }
}

impl Panel {
    /// Every entry, interfaces first, then layouts, then modules, each by name.
    pub fn entries(&self) -> Vec<Entry<'_>> {
        let mut out = Vec::new();
        for (name, e) in &self.interfaces {
            out.push(Entry {
                kind: Kind::Interface,
                name,
                label: &e.label,
                types: &e.types,
                icon: None,
                source: &e.source,
            });
        }
        for (name, e) in &self.layouts {
            out.push(Entry {
                kind: Kind::Layout,
                name,
                label: &e.label,
                types: &[],
                icon: None,
                source: &e.source,
            });
        }
        for (name, e) in &self.modules {
            out.push(Entry {
                kind: Kind::Module,
                name,
                label: &e.label,
                types: &[],
                icon: e.icon.as_deref(),
                source: &e.source,
            });
        }
        out
    }

    /// One entry by kind and name.
    pub fn entry(&self, kind: Kind, name: &str) -> Option<Entry<'_>> {
        self.entries().into_iter().find(|e| e.kind == kind && e.name == name)
    }

    /// Checks every limit of the panel section.
    pub fn validate(&self) -> CoreResult<()> {
        check_access("read", &self.access.read)?;
        check_access("write", &self.access.write)?;
        for (kind, count) in [
            ("interfaces", self.interfaces.len()),
            ("layouts", self.layouts.len()),
            ("modules", self.modules.len()),
        ] {
            if count > MAX_ENTRIES {
                return bad(format!("at most {MAX_ENTRIES} {kind}"));
            }
        }
        let entries = self.entries();
        if entries.is_empty() {
            return bad("the panel section needs at least one interface, layout or module");
        }
        let mut total = 0usize;
        for e in &entries {
            let what = format!("{} `{}`", e.kind.as_str(), e.name);
            if !valid_name(e.name) {
                return bad(format!(
                    "{what}: names are lowercase letters, digits and underscores, starting with a letter, at most 40"
                ));
            }
            check_label(&what, e.label)?;
            if e.source.trim().is_empty() {
                return bad(format!("{what} has no source"));
            }
            total += e.source.len();
        }
        for (name, e) in &self.interfaces {
            if e.types.is_empty() {
                return bad(format!("interface `{name}` must list the field types it edits"));
            }
            for (i, t) in e.types.iter().enumerate() {
                if !INTERFACE_TYPES.contains(t) {
                    return bad(format!(
                        "interface `{name}`: type {} cannot be edited by an extension",
                        type_name(*t)
                    ));
                }
                if e.types[..i].contains(t) {
                    return bad(format!("interface `{name}`: type {} is listed twice", type_name(*t)));
                }
            }
        }
        for (name, e) in &self.modules {
            if let Some(icon) = &e.icon
                && !valid_icon(icon)
            {
                return bad(format!("module `{name}`: `{icon}` is not an icon name"));
            }
        }
        if total > MAX_SOURCE_BYTES {
            return bad(format!("panel source is larger than {MAX_SOURCE_BYTES} bytes"));
        }
        Ok(())
    }
}

/// A field type's serde name (`big_integer`, `date_time`...).
pub fn type_name(t: FieldType) -> String {
    serde_json::to_value(t)
        .ok()
        .and_then(|v| v.as_str().map(str::to_owned))
        .unwrap_or_default()
}

/// A reference to a panel entry: `<plugin>.<name>`.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct Reference {
    pub plugin: String,
    pub name: String,
}

impl std::fmt::Display for Reference {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}.{}", self.plugin, self.name)
    }
}

/// Parses `<plugin>.<name>`: a plugin id (a user identifier) and an entry name.
pub fn parse_reference(s: &str) -> CoreResult<Reference> {
    let refuse = || CoreError::InvalidConfig(format!("`{s}` is not an extension reference (plugin.name)"));
    let (plugin, name) = s.split_once('.').ok_or_else(refuse)?;
    Ident::parse_user(plugin).map_err(|_| refuse())?;
    if !valid_name(name) {
        return Err(refuse());
    }
    Ok(Reference {
        plugin: plugin.to_owned(),
        name: name.to_owned(),
    })
}

/// True when a field interface id names an extension (`ext:...`).
pub fn is_extension_interface(id: &str) -> bool {
    id.starts_with(INTERFACE_PREFIX)
}

/// Parses an `ext:<plugin>.<name>` interface id.
pub fn parse_interface(id: &str) -> CoreResult<Reference> {
    let rest = id
        .strip_prefix(INTERFACE_PREFIX)
        .ok_or_else(|| CoreError::InvalidConfig(format!("`{id}` is not an extension interface")))?;
    parse_reference(rest)
}

/// Checks extension options: an object (or null) of at most [`MAX_OPTIONS_BYTES`].
pub fn check_options(options: &Value) -> CoreResult<()> {
    match options {
        Value::Null => Ok(()),
        Value::Object(_) => {
            if serde_json::to_string(options).map_or(usize::MAX, |s| s.len()) > MAX_OPTIONS_BYTES {
                return Err(CoreError::InvalidConfig(format!(
                    "extension options are larger than {MAX_OPTIONS_BYTES} bytes"
                )));
            }
            Ok(())
        }
        _ => Err(CoreError::InvalidConfig("extension options must be an object".into())),
    }
}

/// Makes plugin source safe to place inside an inline `<script>`: `</`
/// becomes `<\/` and `<!--` becomes `<\!--`, so the text can neither close
/// the script element nor switch the HTML parser into its escaped states.
pub fn escape_script(source: &str) -> String {
    source.replace("</", "<\\/").replace("<!--", "<\\!--")
}

/// A use of a panel entry by the data model.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub enum Use {
    /// `collection.field` uses an extension interface on a field of this type.
    Field {
        collection: String,
        field: String,
        field_type: FieldTypeName,
        reference: Reference,
    },
    /// The collection's default layout is an extension.
    Layout { collection: String, reference: Reference },
}

/// A field type as its serde name, so uses sort and compare.
pub type FieldTypeName = String;

impl Use {
    pub fn reference(&self) -> &Reference {
        match self {
            Use::Field { reference, .. } | Use::Layout { reference, .. } => reference,
        }
    }

    pub fn kind(&self) -> Kind {
        match self {
            Use::Field { .. } => Kind::Interface,
            Use::Layout { .. } => Kind::Layout,
        }
    }

    /// Who uses it: `field:posts.rating` or `layout:posts`.
    pub fn by(&self) -> String {
        match self {
            Use::Field { collection, field, .. } => format!("field:{collection}.{field}"),
            Use::Layout { collection, .. } => format!("layout:{collection}"),
        }
    }
}

/// Every panel entry the collection uses. References that do not parse are
/// left out (they were refused when saved).
pub fn uses(c: &Collection) -> Vec<Use> {
    let mut out = Vec::new();
    for f in &c.fields {
        if let Some(id) = f.meta.interface.as_deref()
            && let Ok(reference) = parse_interface(id)
        {
            out.push(Use::Field {
                collection: c.name.to_string(),
                field: f.name.to_string(),
                field_type: type_name(f.kind),
                reference,
            });
        }
    }
    if let Some(Layout::Extension { extension, .. }) = &c.meta.layout
        && let Ok(reference) = parse_reference(extension)
    {
        out.push(Use::Layout {
            collection: c.name.to_string(),
            reference,
        });
    }
    out
}

/// What the server knows about an installed plugin's panel.
pub trait Lookup {
    /// The plugin's panel when it is installed and enabled; `Err` with a
    /// reason (not installed, disabled) otherwise.
    fn panel(&self, plugin: &str) -> Result<Option<&Panel>, String>;
}

/// Checks that a use fits the plugin's panel: the entry exists and, for an
/// interface, its types include the field's type.
pub fn check_use(u: &Use, panel: Option<&Panel>) -> CoreResult<()> {
    let r = u.reference();
    let Some(entry) = panel.and_then(|p| p.entry(u.kind(), &r.name)) else {
        return Err(CoreError::InvalidConfig(format!(
            "{}: plugin `{}` has no panel {} `{}`",
            u.by(),
            r.plugin,
            u.kind().as_str(),
            r.name
        )));
    };
    if let Use::Field { field_type, .. } = u
        && !entry.types.iter().any(|t| type_name(*t) == *field_type)
    {
        return Err(CoreError::InvalidConfig(format!(
            "{}: interface `ext:{r}` does not edit {field_type} fields",
            u.by()
        )));
    }
    Ok(())
}

/// Checks the panel entries `new` uses that `old` (the stored definition,
/// if any) did not already use the same way. Existing uses are left alone,
/// so disabling a plugin never blocks other edits: the panel falls back.
pub fn check_collection(old: Option<&Collection>, new: &Collection, lookup: &dyn Lookup) -> CoreResult<()> {
    let before = old.map(uses).unwrap_or_default();
    for u in uses(new) {
        if before.contains(&u) {
            continue;
        }
        let panel = lookup
            .panel(&u.reference().plugin)
            .map_err(|why| CoreError::InvalidConfig(format!("{}: {why}", u.by())))?;
        check_use(&u, panel)?;
    }
    Ok(())
}

/// Plugin ids the collection's panel references name.
pub fn plugins_used(c: &Collection) -> Vec<String> {
    let mut ids: Vec<String> = uses(c).into_iter().map(|u| u.reference().plugin.clone()).collect();
    ids.sort();
    ids.dedup();
    ids
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn panel(v: Value) -> Panel {
        serde_json::from_value(v).unwrap()
    }

    fn sample() -> Panel {
        panel(json!({
            "access": {"read": ["articles", "*"], "write": ["articles"]},
            "interfaces": {"stars": {"label": {"ar": "نجوم", "en": "Stars"}, "types": ["integer", "big_integer"], "source": "majan.ready(() => {});"}},
            "layouts": {"timeline": {"label": {"en": "Timeline"}, "source": "1"}},
            "modules": {"stats": {"label": {"en": "Stats"}, "icon": "chart-bar", "source": "2"}}
        }))
    }

    #[test]
    fn a_good_panel_passes() {
        let p = sample();
        p.validate().unwrap();
        assert_eq!(p.entries().len(), 3);
        assert_eq!(p.entry(Kind::Module, "stats").unwrap().icon, Some("chart-bar"));
        assert!(p.entry(Kind::Layout, "stats").is_none());
        assert!(p.access.reads("articles") && p.access.reads("other"));
        assert!(p.access.writes("articles") && !p.access.writes("other"));
        // One kind alone is enough; a module needs no icon.
        panel(json!({"modules": {"m": {"label": {"en": "M"}, "source": "x"}}}))
            .validate()
            .unwrap();
    }

    #[test]
    fn needs_an_entry() {
        assert!(Panel::default().validate().is_err());
        assert!(panel(json!({"access": {"read": ["*"]}})).validate().is_err());
    }

    #[test]
    fn names_are_checked() {
        for name in [
            "Stars",
            "1stars",
            "_stars",
            "st-ars",
            "st.ars",
            "",
            "a'b",
            "a b",
            "../x",
            "x;drop",
            "ستار",
            "abcdefghijabcdefghijabcdefghijabcdefghijk",
        ] {
            let p = panel(json!({"layouts": {name: {"label": {"en": "x"}, "source": "1"}}}));
            assert!(p.validate().is_err(), "{name:?}");
        }
        assert!(valid_name("a"));
        assert!(valid_name("abcdefghijabcdefghijabcdefghijabcdefghij"));
        assert!(valid_name("a_1"));
    }

    #[test]
    fn entry_count_is_limited() {
        let mut layouts = serde_json::Map::new();
        for i in 0..=MAX_ENTRIES {
            layouts.insert(format!("l{i}"), json!({"label": {"en": "x"}, "source": "1"}));
        }
        assert!(panel(json!({"layouts": layouts.clone()})).validate().is_err());
        layouts.remove("l0");
        panel(json!({"layouts": layouts})).validate().unwrap();
    }

    #[test]
    fn labels_are_checked() {
        let with = |label: Value| panel(json!({"modules": {"m": {"label": label, "source": "x"}}})).validate();
        assert!(with(json!({})).is_err(), "no locale");
        assert!(with(json!({"en": "x".repeat(81)})).is_err());
        with(json!({"ar": "ن".repeat(80)})).unwrap();
        assert!(with(json!({"en us": "x"})).is_err());
        assert!(with(json!({"": "x"})).is_err());
        let many: serde_json::Map<String, Value> = (0..21).map(|i| (format!("l{i}"), json!("x"))).collect();
        assert!(with(Value::Object(many)).is_err());
    }

    #[test]
    fn interface_types_are_scalars() {
        let with = |types: Value| {
            panel(json!({"interfaces": {"i": {"label": {"en": "x"}, "types": types, "source": "x"}}})).validate()
        };
        with(json!([
            "string",
            "text",
            "integer",
            "big_integer",
            "decimal",
            "boolean",
            "date",
            "date_time",
            "json",
            "uuid"
        ]))
        .unwrap();
        assert!(with(json!([])).is_err(), "empty");
        assert!(with(json!(["alias"])).is_err(), "relations never");
        assert!(with(json!(["encrypted"])).is_err());
        assert!(with(json!(["string", "string"])).is_err());
        assert!(
            serde_json::from_value::<Panel>(json!({"interfaces": {"i": {"types": ["m2o"], "source": "x"}}})).is_err()
        );
    }

    #[test]
    fn icons_are_checked() {
        let with = |icon: &str| {
            panel(json!({"modules": {"m": {"label": {"en": "x"}, "icon": icon, "source": "x"}}})).validate()
        };
        with("chart-bar").unwrap();
        for icon in ["", "Chart", "chart_bar", "<svg>", &"a".repeat(41)] {
            assert!(with(icon).is_err(), "{icon}");
        }
    }

    #[test]
    fn access_is_checked() {
        let with = |access: Value| {
            panel(json!({"access": access, "modules": {"m": {"label": {"en": "x"}, "source": "x"}}})).validate()
        };
        with(json!({"read": ["articles", "_drafts"], "write": ["*"]})).unwrap();
        assert!(with(json!({"read": ["majan_files"]})).is_err(), "system collections");
        assert!(with(json!({"write": ["majan_users"]})).is_err());
        assert!(with(json!({"read": ["users"]})).is_err(), "reserved names");
        assert!(with(json!({"read": ["Bad Name"]})).is_err());
        assert!(with(json!({"write": ["x\"; drop table y"]})).is_err());
        let many: Vec<String> = (0..51).map(|i| format!("c{i}")).collect();
        assert!(with(json!({"read": many})).is_err());
    }

    #[test]
    fn sources_are_limited() {
        let half = "x".repeat(MAX_SOURCE_BYTES / 2);
        let p = panel(json!({"layouts": {
            "a": {"label": {"en": "x"}, "source": half},
            "b": {"label": {"en": "x"}, "source": half}
        }}));
        p.validate().unwrap();
        let p = panel(json!({"layouts": {
            "a": {"label": {"en": "x"}, "source": half},
            "b": {"label": {"en": "x"}, "source": format!("{half}x")}
        }}));
        assert!(p.validate().is_err());
        assert!(
            panel(json!({"layouts": {"a": {"label": {"en": "x"}, "source": "  "}}}))
                .validate()
                .is_err()
        );
    }

    #[test]
    fn references_parse() {
        assert_eq!(
            parse_interface("ext:demo.stars").unwrap(),
            Reference {
                plugin: "demo".into(),
                name: "stars".into()
            }
        );
        assert_eq!(parse_reference("demo.timeline").unwrap().to_string(), "demo.timeline");
        for bad in [
            "ext:demo",
            "ext:.stars",
            "ext:demo.",
            "ext:Demo.stars",
            "ext:demo.Stars",
            "ext:majan_x.stars",
            "ext:demo.stars.x",
            "ext:../etc.passwd",
            "ext:demo.st'ars",
            "demo.stars",
            "ext:users.x",
        ] {
            assert!(parse_interface(bad).is_err(), "{bad}");
        }
        assert!(is_extension_interface("ext:a.b") && !is_extension_interface("rating"));
    }

    #[test]
    fn options_are_objects_of_limited_size() {
        check_options(&Value::Null).unwrap();
        check_options(&json!({"max": 5})).unwrap();
        assert!(check_options(&json!([1])).is_err());
        assert!(check_options(&json!("x")).is_err());
        assert!(check_options(&json!({"x": "y".repeat(MAX_OPTIONS_BYTES)})).is_err());
    }

    #[test]
    fn scripts_are_escaped() {
        let s = escape_script("a</script><script>alert(1)</script><!-- b </SCRIPT");
        assert!(!s.contains("</"));
        assert!(!s.contains("<!--"));
        assert_eq!(s, "a<\\/script><script>alert(1)<\\/script><\\!-- b <\\/SCRIPT");
        assert_eq!(escape_script("if (a < b) {}"), "if (a < b) {}");
    }

    struct Installed(BTreeMap<String, Option<Panel>>);
    impl Lookup for Installed {
        fn panel(&self, plugin: &str) -> Result<Option<&Panel>, String> {
            match self.0.get(plugin) {
                Some(p) => Ok(p.as_ref()),
                None => Err(format!("plugin `{plugin}` is not installed and enabled")),
            }
        }
    }

    fn articles(interface: &str, kind: &str, layout: Option<Value>) -> Collection {
        let mut v = json!({
            "name": "articles",
            "fields": [{"name": "rating", "type": kind, "nullable": true, "meta": {"interface": interface}}]
        });
        if let Some(l) = layout {
            v["meta"] = json!({"layout": l});
        }
        serde_json::from_value(v).unwrap()
    }

    #[test]
    fn collections_are_checked_against_installed_panels() {
        let lookup = Installed(BTreeMap::from([
            ("demo".to_owned(), Some(sample())),
            ("ops".to_owned(), None),
        ]));
        let ok = articles(
            "ext:demo.stars",
            "integer",
            Some(json!({"type": "extension", "extension": "demo.timeline"})),
        );
        check_collection(None, &ok, &lookup).unwrap();
        assert_eq!(plugins_used(&ok), vec!["demo".to_owned()]);
        assert_eq!(uses(&ok).len(), 2);

        // Wrong type, unknown entry, unknown plugin, a plugin with no panel.
        assert!(check_collection(None, &articles("ext:demo.stars", "string", None), &lookup).is_err());
        assert!(check_collection(None, &articles("ext:demo.nope", "integer", None), &lookup).is_err());
        assert!(check_collection(None, &articles("ext:gone.stars", "integer", None), &lookup).is_err());
        assert!(check_collection(None, &articles("ext:ops.stars", "integer", None), &lookup).is_err());
        let bad_layout = articles(
            "rating",
            "integer",
            Some(json!({"type": "extension", "extension": "demo.stats"})),
        );
        assert!(
            check_collection(None, &bad_layout, &lookup).is_err(),
            "a module is not a layout"
        );

        // Uses already stored are not checked again (the plugin may be disabled now).
        let gone = Installed(BTreeMap::new());
        check_collection(Some(&ok), &ok, &gone).unwrap();
        let mut renamed = ok.clone();
        renamed.fields[0].meta.labels = BTreeMap::from([("en".to_owned(), "Rating".to_owned())]);
        check_collection(Some(&ok), &renamed, &gone).unwrap();
        // A new use is.
        let other = articles("ext:demo.other", "integer", None);
        assert!(check_collection(Some(&ok), &other, &gone).is_err());
    }
}
