//! Field interfaces: the editor a field uses in the panel, and the server
//! rules that come with it.
//!
//! The catalog (`interfaces.json`) is shared with the panel, which checks it
//! with `npm run check:interfaces`. For each interface it lists the field
//! types it fits, whether it is a relation editor, and the options it takes.
//!
//! The server enforces three things:
//! - a field's interface exists, fits its type or relation, and its options
//!   match the catalog (unknown keys and wrong kinds are refused);
//! - values written through an interface that has a shape (color, slug,
//!   icon, tags, checkboxes, list, blocks, geo point, rich text) have that
//!   shape; rich text documents are checked by `richtext::check_doc`;
//! - bounds and choices stay in `Rules` (`min`, `max`, `choices`), so a slider
//!   or a select is checked by the same rules as any other field.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::OnceLock;

use regex::Regex;
use serde::Deserialize;
use serde_json::{Map, Value};

use crate::error::{CoreError, CoreResult};
use crate::ident::Ident;
use crate::schema::{FILES, Field, FieldType, Relation};

/// Largest serialized size of one field's interface options.
pub const MAX_OPTIONS_BYTES: usize = 16 * 1024;
/// Most items a tags, checkboxes or list value may hold by default.
pub const MAX_ITEMS: usize = 100;
/// Most sub-fields one list interface may declare.
pub const MAX_SUBFIELDS: usize = 20;
/// Most block types one blocks interface may declare.
pub const MAX_BLOCK_TYPES: usize = 30;

#[derive(Debug, Clone, Deserialize)]
pub struct Catalog {
    pub format: u32,
    pub interfaces: Vec<Interface>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Interface {
    pub id: String,
    pub group: String,
    /// Field types it fits; empty for relation editors.
    #[serde(default)]
    pub types: Vec<FieldType>,
    /// `file`, `m2o`, `o2m` or `m2m` for relation editors.
    #[serde(default)]
    pub relation: Option<String>,
    /// Usable on translatable fields.
    #[serde(default)]
    pub translatable: bool,
    #[serde(default)]
    pub options: BTreeMap<String, OptionSpec>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum OptionSpec {
    Bool,
    Integer {
        min: Option<i64>,
        max: Option<i64>,
    },
    Number {
        min: Option<f64>,
    },
    String {
        max: usize,
    },
    Strings {
        max_items: usize,
        max: usize,
    },
    Choice {
        values: Vec<String>,
    },
    /// Another field of the same collection.
    Field,
    /// Text per locale.
    Labels,
    /// Choice value → text per locale.
    ChoiceLabels,
    /// Sub-fields of a list item.
    Subfields,
    /// Block types of a blocks field: type, labels and sub-fields each.
    BlockTypes,
    /// Fields of the related collection that name an item (`display`).
    RelatedFields,
    /// A `{{field}}` template over the related collection (`display`).
    RelatedTemplate,
}

/// The shared catalog, parsed once.
pub fn catalog() -> &'static Catalog {
    static CATALOG: OnceLock<Catalog> = OnceLock::new();
    CATALOG.get_or_init(|| {
        serde_json::from_str(include_str!("interfaces.json"))
            .expect("interfaces.json is part of the build")
    })
}

/// The catalog as JSON, as the panel reads it.
pub fn catalog_json() -> &'static Value {
    static JSON: OnceLock<Value> = OnceLock::new();
    JSON.get_or_init(|| {
        serde_json::from_str(include_str!("interfaces.json"))
            .expect("interfaces.json is part of the build")
    })
}

pub fn find(id: &str) -> Option<&'static Interface> {
    catalog().interfaces.iter().find(|i| i.id == id)
}

fn bad<T>(field: &Field, m: impl std::fmt::Display) -> CoreResult<T> {
    Err(CoreError::InvalidConfig(format!("`{}`: {m}", field.name)))
}

/// The field's interface id, with `""` read as none.
pub fn interface_of(field: &Field) -> Option<&str> {
    field.meta.interface.as_deref().filter(|s| !s.is_empty())
}

/// Checks a field's interface and options against the catalog.
pub fn check_meta(field: &Field) -> CoreResult<()> {
    let options = &field.meta.options;
    let Some(id) = interface_of(field) else {
        return match options {
            Value::Null => Ok(()),
            Value::Object(m) if m.is_empty() => Ok(()),
            _ => bad(field, "interface options need an interface"),
        };
    };
    if crate::panel_ext::is_extension_interface(id) {
        return check_extension(field, id);
    }
    let Some(iface) = find(id) else {
        return bad(field, format!("unknown interface `{id}`"));
    };
    match (&iface.relation, &field.relation) {
        (Some(kind), Some(r)) => {
            let fits = match (kind.as_str(), r) {
                ("file", Relation::M2o { collection, .. }) => collection.as_str() == FILES,
                ("m2o", Relation::M2o { .. }) => true,
                ("o2m", Relation::O2m { .. }) => true,
                ("m2m", Relation::M2m { .. }) => true,
                _ => false,
            };
            if !fits {
                return bad(
                    field,
                    format!("interface `{id}` does not fit this relation"),
                );
            }
        }
        (Some(_), None) => return bad(field, format!("interface `{id}` needs a relation")),
        (None, Some(_)) => return bad(field, format!("interface `{id}` cannot edit a relation")),
        (None, None) => {
            if !iface.types.contains(&field.kind) {
                return bad(
                    field,
                    format!("interface `{id}` does not fit type {:?}", field.kind),
                );
            }
        }
    }
    if field.translations.is_some() && !iface.translatable {
        return bad(
            field,
            format!("interface `{id}` cannot edit a translatable field"),
        );
    }
    let map = match options {
        Value::Null => return Ok(()),
        Value::Object(m) => m,
        _ => return bad(field, "interface options must be an object"),
    };
    if serde_json::to_string(options).map_or(0, |s| s.len()) > MAX_OPTIONS_BYTES {
        return bad(field, "interface options are too large");
    }
    for (key, value) in map {
        let Some(spec) = iface.options.get(key) else {
            return bad(field, format!("interface `{id}` has no option `{key}`"));
        };
        if value.is_null() {
            continue;
        }
        check_option(spec, value).map_err(|m| {
            CoreError::InvalidConfig(format!("`{}`: option `{key}`: {m}", field.name))
        })?;
    }
    Ok(())
}

/// An `ext:<plugin>.<name>` interface, checked by shape only: whether the
/// plugin is installed and its entry fits the field is the server's check.
/// Extensions never edit relations, encrypted or translatable fields.
fn check_extension(field: &Field, id: &str) -> CoreResult<()> {
    crate::panel_ext::parse_interface(id)
        .map_err(|e| CoreError::InvalidConfig(format!("`{}`: {e}", field.name)))?;
    if field.relation.is_some() || !crate::panel_ext::INTERFACE_TYPES.contains(&field.kind) {
        return bad(field, format!("extension interface `{id}` cannot edit this field type"));
    }
    if field.translations.is_some() {
        return bad(field, format!("extension interface `{id}` cannot edit a translatable field"));
    }
    crate::panel_ext::check_options(&field.meta.options)
        .map_err(|e| CoreError::InvalidConfig(format!("`{}`: {e}", field.name)))
}

fn labels_ok(v: &Value) -> Result<(), String> {
    let m = v.as_object().ok_or("expected text per locale")?;
    if m.len() > 20 {
        return Err("too many locales".into());
    }
    for (locale, text) in m {
        let short = locale.len() <= 10
            && locale
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-');
        let text = text.as_str().ok_or("expected text")?;
        if !short || text.chars().count() > 100 {
            return Err("locales are short codes and texts at most 100 characters".into());
        }
    }
    Ok(())
}

fn check_option(spec: &OptionSpec, v: &Value) -> Result<(), String> {
    match spec {
        OptionSpec::Bool => v
            .as_bool()
            .map(|_| ())
            .ok_or_else(|| "expected true or false".into()),
        OptionSpec::Integer { min, max } => {
            let n = v.as_i64().ok_or("expected a whole number")?;
            if min.is_some_and(|m| n < m) || max.is_some_and(|m| n > m) {
                return Err(format!(
                    "must be between {} and {}",
                    min.unwrap_or(i64::MIN),
                    max.unwrap_or(i64::MAX)
                ));
            }
            Ok(())
        }
        OptionSpec::Number { min } => {
            let n = v.as_f64().ok_or("expected a number")?;
            if min.is_some_and(|m| n <= m) {
                return Err("must be positive".into());
            }
            Ok(())
        }
        OptionSpec::String { max } => {
            let s = v.as_str().ok_or("expected text")?;
            if s.chars().count() > *max {
                return Err(format!("at most {max} characters"));
            }
            Ok(())
        }
        OptionSpec::Strings { max_items, max } => {
            let a = v.as_array().ok_or("expected a list of texts")?;
            if a.len() > *max_items {
                return Err(format!("at most {max_items} items"));
            }
            for s in a {
                let s = s.as_str().ok_or("expected a list of texts")?;
                if s.is_empty() || s.chars().count() > *max {
                    return Err(format!("each item is 1-{max} characters"));
                }
            }
            Ok(())
        }
        OptionSpec::Choice { values } => {
            let s = v.as_str().ok_or("expected text")?;
            if !values.iter().any(|x| x == s) {
                return Err(format!("must be one of {}", values.join(", ")));
            }
            Ok(())
        }
        OptionSpec::Field => {
            let s = v.as_str().ok_or("expected a field name")?;
            Ident::parse(s).map(|_| ()).map_err(|e| e.to_string())
        }
        OptionSpec::Labels => labels_ok(v),
        OptionSpec::ChoiceLabels => {
            let m = v.as_object().ok_or("expected labels per choice")?;
            if m.len() > 200 {
                return Err("at most 200 choices".into());
            }
            m.values().try_for_each(labels_ok)
        }
        OptionSpec::Subfields => subfields_ok(v, false),
        OptionSpec::RelatedFields => crate::display::fields_shape(v),
        OptionSpec::RelatedTemplate => crate::display::template_shape(v),
        OptionSpec::BlockTypes => {
            let a = v.as_array().ok_or("expected a list of block types")?;
            if a.is_empty() || a.len() > MAX_BLOCK_TYPES {
                return Err(format!("1-{MAX_BLOCK_TYPES} block types"));
            }
            let mut types = BTreeSet::new();
            for b in a {
                let o = b.as_object().ok_or("expected a block type object")?;
                if o.keys()
                    .any(|k| !matches!(k.as_str(), "type" | "labels" | "fields"))
                {
                    return Err("a block type has type, labels and fields only".into());
                }
                let t = o
                    .get("type")
                    .and_then(Value::as_str)
                    .ok_or("a block type needs a type")?;
                Ident::parse(t).map_err(|e| e.to_string())?;
                if !types.insert(t) {
                    return Err(format!("block type `{t}` appears twice"));
                }
                if let Some(l) = o.get("labels") {
                    labels_ok(l)?;
                }
                if let Some(f) = o.get("fields") {
                    subfields_ok(f, true).map_err(|m| format!("block `{t}`: {m}"))?;
                }
            }
            Ok(())
        }
    }
}

fn subfields_ok(v: &Value, may_be_empty: bool) -> Result<(), String> {
    let a = v.as_array().ok_or("expected a list of sub-fields")?;
    if (a.is_empty() && !may_be_empty) || a.len() > MAX_SUBFIELDS {
        return Err(format!("1-{MAX_SUBFIELDS} sub-fields"));
    }
    let mut names = BTreeSet::new();
    for sf in a {
        let o = sf.as_object().ok_or("expected a sub-field object")?;
        if o.keys()
            .any(|k| !matches!(k.as_str(), "name" | "kind" | "labels"))
        {
            return Err("a sub-field has name, kind and labels only".into());
        }
        let name = o
            .get("name")
            .and_then(Value::as_str)
            .ok_or("a sub-field needs a name")?;
        Ident::parse(name).map_err(|e| e.to_string())?;
        if !names.insert(name) {
            return Err(format!("sub-field `{name}` appears twice"));
        }
        let kind = o.get("kind").and_then(Value::as_str).unwrap_or("");
        if SubKind::parse(kind).is_none() {
            return Err(format!(
                "sub-field `{name}`: kind is string, text, rich_text, number, boolean or date"
            ));
        }
        if let Some(l) = o.get("labels") {
            labels_ok(l)?;
        }
    }
    Ok(())
}

#[derive(Clone, Copy)]
enum SubKind {
    String,
    Text,
    RichText,
    Number,
    Boolean,
    Date,
}

impl SubKind {
    fn parse(s: &str) -> Option<Self> {
        Some(match s {
            "string" => Self::String,
            "text" => Self::Text,
            "rich_text" => Self::RichText,
            "number" => Self::Number,
            "boolean" => Self::Boolean,
            "date" => Self::Date,
            _ => return None,
        })
    }

    fn accepts(self, v: &Value) -> bool {
        match (self, v) {
            (_, Value::Null) => true,
            (Self::String, Value::String(s)) => s.chars().count() <= 1000,
            (Self::Text, Value::String(s)) => s.chars().count() <= 10_000,
            (Self::RichText, v) => crate::richtext::check_doc(v).is_ok(),
            (Self::Number, Value::Number(_)) => true,
            (Self::Boolean, Value::Bool(_)) => true,
            (Self::Date, Value::String(s)) => date_re().is_match(s),
            _ => false,
        }
    }
}

fn re(cell: &'static OnceLock<Regex>, p: &str) -> &'static Regex {
    cell.get_or_init(|| Regex::new(p).expect("fixed pattern"))
}
fn date_re() -> &'static Regex {
    static R: OnceLock<Regex> = OnceLock::new();
    re(&R, r"^\d{4}-\d{2}-\d{2}$")
}
fn color_re() -> &'static Regex {
    static R: OnceLock<Regex> = OnceLock::new();
    re(&R, r"^#[0-9a-fA-F]{6}(?:[0-9a-fA-F]{2})?$")
}
fn ascii_slug_re() -> &'static Regex {
    static R: OnceLock<Regex> = OnceLock::new();
    re(&R, r"^[a-z0-9]+(?:-[a-z0-9]+)*$")
}
fn unicode_slug_re() -> &'static Regex {
    static R: OnceLock<Regex> = OnceLock::new();
    re(&R, r"^[\p{Ll}\p{Lo}\p{Nd}]+(?:-[\p{Ll}\p{Lo}\p{Nd}]+)*$")
}

fn option<'a>(field: &'a Field, key: &str) -> Option<&'a Value> {
    field.meta.options.get(key).filter(|v| !v.is_null())
}

/// Checks a non-null value written through the field's interface. Types,
/// bounds and choices are checked elsewhere (`FieldType::accepts`, `Rules`).
pub fn check_value(field: &Field, value: &Value) -> CoreResult<()> {
    if value.is_null() || field.translations.is_some() {
        return Ok(());
    }
    let bad = |reason: String| {
        Err(CoreError::InvalidValue {
            field: field.name.to_string(),
            reason,
        })
    };
    match interface_of(field) {
        Some("color") => {
            if !value.as_str().is_some_and(|s| color_re().is_match(s)) {
                return bad("expected a color like #1f8a70".into());
            }
        }
        Some("slug") => {
            let arabic = option(field, "arabic")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let ok = value.as_str().is_some_and(|s| {
                s.chars().count() <= 200
                    && if arabic {
                        unicode_slug_re().is_match(s)
                    } else {
                        ascii_slug_re().is_match(s)
                    }
            });
            if !ok {
                return bad(if arabic {
                    "expected lowercase words joined by hyphens".into()
                } else {
                    "expected lowercase latin letters and digits joined by hyphens".into()
                });
            }
        }
        Some("icon") => {
            if !value
                .as_str()
                .is_some_and(|s| s.len() <= 64 && ascii_slug_re().is_match(s))
            {
                return bad("expected an icon name like shopping-cart".into());
            }
        }
        Some("tags") => {
            let Some(a) = value.as_array() else {
                return bad("expected a list of tags".into());
            };
            if a.len() > MAX_ITEMS {
                return bad(format!("at most {MAX_ITEMS} tags"));
            }
            let mut seen = BTreeSet::new();
            for t in a {
                let Some(s) = t
                    .as_str()
                    .filter(|s| !s.trim().is_empty() && s.chars().count() <= 100)
                else {
                    return bad("each tag is 1-100 characters of text".into());
                };
                if !seen.insert(s) {
                    return bad(format!("tag `{s}` appears twice"));
                }
            }
        }
        Some("checkboxes") => {
            let Some(a) = value.as_array() else {
                return bad("expected a list of choices".into());
            };
            if a.len() > MAX_ITEMS {
                return bad(format!("at most {MAX_ITEMS} choices"));
            }
            let mut seen = BTreeSet::new();
            for v in a {
                if !(v.is_string() || v.is_number()) || !seen.insert(v.to_string()) {
                    return bad("choices are distinct texts or numbers".into());
                }
            }
        }
        Some("list") => {
            let Some(a) = value.as_array() else {
                return bad("expected a list of items".into());
            };
            let max = option(field, "max_items")
                .and_then(Value::as_u64)
                .map_or(MAX_ITEMS, |n| n as usize);
            if a.len() > max {
                return bad(format!("at most {max} items"));
            }
            let subs = subkinds(option(field, "fields"));
            for item in a {
                let Some(o) = item.as_object() else {
                    return bad("each item is an object".into());
                };
                if let Err(m) = item_ok(&subs, o) {
                    return bad(m);
                }
            }
        }
        Some("blocks") => {
            let Some(a) = value.as_array() else {
                return bad("expected a list of blocks".into());
            };
            let max = option(field, "max_items")
                .and_then(Value::as_u64)
                .map_or(MAX_ITEMS, |n| n as usize);
            if a.len() > max {
                return bad(format!("at most {max} blocks"));
            }
            let types: BTreeMap<&str, BTreeMap<&str, SubKind>> = option(field, "blocks")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(|b| Some((b.get("type")?.as_str()?, subkinds(b.get("fields")))))
                .collect();
            let mut ids = BTreeSet::new();
            for block in a {
                let Some(o) = block.as_object() else {
                    return bad("each block is an object".into());
                };
                if o.keys()
                    .any(|k| !matches!(k.as_str(), "type" | "data" | "id"))
                {
                    return bad("a block has type, data and id only".into());
                }
                let t = o.get("type").and_then(Value::as_str).unwrap_or("");
                let Some(subs) = types.get(t) else {
                    return bad(format!("`{t}` is not a block type of this field"));
                };
                if let Some(id) = o.get("id") {
                    let ok = id.as_str().is_some_and(|s| {
                        (1..=64).contains(&s.len())
                            && s.bytes()
                                .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
                    });
                    if !ok || !ids.insert(id.to_string()) {
                        return bad("block ids are distinct, 1-64 letters, digits, - or _".into());
                    }
                }
                let data = match o.get("data") {
                    None | Some(Value::Null) => &Map::new(),
                    Some(Value::Object(d)) => d,
                    Some(_) => return bad("block data is an object".into()),
                };
                if let Err(m) = item_ok(subs, data) {
                    return bad(format!("block `{t}`: {m}"));
                }
            }
        }
        Some("rich_text") => {
            if let Err(m) = crate::richtext::check_doc(value) {
                return bad(m);
            }
        }
        Some("geo_point") if !geo_ok(value.as_object()) => {
            return bad("expected {\"lat\": -90..90, \"lng\": -180..180}".into());
        }
        _ => {}
    }
    Ok(())
}

/// Sub-field name → kind, from a `fields` option.
fn subkinds(fields: Option<&Value>) -> BTreeMap<&str, SubKind> {
    fields
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|sf| {
            let name = sf.get("name")?.as_str()?;
            let kind = SubKind::parse(sf.get("kind")?.as_str()?)?;
            Some((name, kind))
        })
        .collect()
}

/// One list item or block's data against its sub-fields.
fn item_ok(subs: &BTreeMap<&str, SubKind>, o: &Map<String, Value>) -> Result<(), String> {
    for (k, v) in o {
        match subs.get(k.as_str()) {
            None => return Err(format!("no field `{k}`")),
            Some(kind) if !kind.accepts(v) => {
                return Err(format!("field `{k}` has the wrong type"));
            }
            _ => {}
        }
    }
    Ok(())
}

fn geo_ok(o: Option<&Map<String, Value>>) -> bool {
    let Some(o) = o else { return false };
    let num = |k: &str| o.get(k).and_then(Value::as_f64);
    o.len() == 2
        && num("lat").is_some_and(|v| (-90.0..=90.0).contains(&v))
        && num("lng").is_some_and(|v| (-180.0..=180.0).contains(&v))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn field(v: Value) -> Field {
        serde_json::from_value(v).unwrap()
    }

    #[test]
    fn relation_editors_take_a_control_and_display_options() {
        let rel = |kind: &str, iface: &str, options: Value| {
            let (ty, extra) = if kind == "o2m" {
                ("alias", json!({"kind": "o2m", "collection": "orders", "field": "customer"}))
            } else if kind == "m2m" {
                ("alias", json!({"kind": "m2m", "collection": "tags"}))
            } else {
                ("big_integer", json!({"kind": "m2o", "collection": "customers"}))
            };
            check_meta(&field(json!({"name": "r", "type": ty, "relation": extra, "meta": {"interface": iface, "options": options}})))
        };
        rel("m2o", "m2o", json!({"control": "radio", "display_fields": ["name", "phone"], "display_template": "{{name}}"})).unwrap();
        rel("m2m", "m2m", json!({"control": "checkboxes", "display_fields": ["name"]})).unwrap();
        rel("o2m", "o2m", json!({"control": "table", "display_fields": ["number", "total"]})).unwrap();
        for (kind, opts) in [
            ("m2o", json!({"control": "checkboxes"})),
            ("m2m", json!({"control": "radio"})),
            ("o2m", json!({"control": "select"})),
            ("m2o", json!({"display_fields": []})),
            ("m2o", json!({"display_fields": ["Bad Name"]})),
            ("m2o", json!({"display_template": "no slots"})),
            ("m2o", json!({"columns": ["a"]})),
        ] {
            assert!(rel(kind, kind, opts.clone()).is_err(), "{kind} {opts}");
        }
    }

    #[test]
    fn catalog_parses_and_ids_are_unique() {
        let c = catalog();
        assert_eq!(c.format, 1);
        let ids: BTreeSet<_> = c.interfaces.iter().map(|i| i.id.as_str()).collect();
        assert_eq!(ids.len(), c.interfaces.len());
        for i in &c.interfaces {
            assert!(
                i.relation.is_some() != !i.types.is_empty(),
                "{}: types or relation",
                i.id
            );
        }
    }

    #[test]
    fn meta_must_fit_the_catalog() {
        let ok = |v: Value| check_meta(&field(v));
        ok(json!({"name": "title", "type": "string", "meta": {"interface": "input", "options": {"prefix": "SAR"}}})).unwrap();
        ok(json!({"name": "title", "type": "string", "meta": {"interface": ""}})).unwrap();
        ok(json!({"name": "title", "type": "string"})).unwrap();
        assert!(ok(json!({"name": "t", "type": "string", "meta": {"interface": "nope"}})).is_err());
        assert!(
            ok(json!({"name": "t", "type": "boolean", "meta": {"interface": "slider"}})).is_err(),
            "wrong type"
        );
        assert!(ok(json!({"name": "t", "type": "string", "meta": {"interface": "input", "options": {"evil": 1}}})).is_err(), "unknown option");
        assert!(ok(json!({"name": "t", "type": "string", "meta": {"interface": "input", "options": {"prefix": 5}}})).is_err(), "wrong kind");
        assert!(
            ok(json!({"name": "t", "type": "string", "meta": {"options": {"prefix": "x"}}}))
                .is_err(),
            "options need an interface"
        );
        assert!(ok(json!({"name": "t", "type": "text", "meta": {"interface": "code", "options": {"language": "cobol"}}})).is_err());
        assert!(ok(json!({"name": "t", "type": "string", "translations": {"required": []}, "meta": {"interface": "slug"}})).is_err(), "not translatable");
        ok(json!({"name": "t", "type": "string", "translations": {"required": []}, "meta": {"interface": "input"}})).unwrap();
        // Relation editors.
        ok(json!({"name": "cover", "type": "big_integer", "relation": {"kind": "m2o", "collection": "majan_files"}, "meta": {"interface": "image"}})).unwrap();
        assert!(ok(json!({"name": "cat", "type": "big_integer", "relation": {"kind": "m2o", "collection": "cats"}, "meta": {"interface": "image"}})).is_err());
        assert!(ok(json!({"name": "cat", "type": "big_integer", "relation": {"kind": "m2o", "collection": "cats"}, "meta": {"interface": "input"}})).is_err());
        assert!(
            ok(json!({"name": "n", "type": "big_integer", "meta": {"interface": "m2o"}})).is_err()
        );
        // List sub-fields.
        let list = |fields: Value| {
            ok(
                json!({"name": "rows", "type": "json", "meta": {"interface": "list", "options": {"fields": fields}}}),
            )
        };
        list(json!([{"name": "label", "kind": "string", "labels": {"ar": "الاسم"}}, {"name": "qty", "kind": "number"}])).unwrap();
        assert!(
            list(json!([{"name": "a", "kind": "string"}, {"name": "a", "kind": "number"}]))
                .is_err()
        );
        assert!(list(json!([{"name": "a", "kind": "blob"}])).is_err());
        assert!(list(json!([{"name": "a", "kind": "string", "x": 1}])).is_err());
        assert!(list(json!([])).is_err());

        let blocks = |b: Value| {
            check_meta(&field(
                json!({"name": "body", "type": "json", "meta": {"interface": "blocks", "options": {"blocks": b}}}),
            ))
        };
        blocks(json!([{"type": "hero", "fields": [{"name": "body", "kind": "rich_text"}]}, {"type": "divider", "fields": []}])).unwrap();
        assert!(blocks(json!([])).is_err());
        assert!(blocks(json!([{"type": "a"}, {"type": "a"}])).is_err());
        assert!(blocks(json!([{"type": "bad type"}])).is_err());
        assert!(blocks(json!([{"type": "a", "html": "x"}])).is_err());
        assert!(blocks(json!([{"type": "a", "fields": [{"name": "x", "kind": "blob"}]}])).is_err());
        assert!(
            check_meta(&field(
                json!({"name": "d", "type": "text", "meta": {"interface": "rich_text"}})
            ))
            .is_err(),
            "json only"
        );
    }

    #[test]
    fn extension_interfaces_are_checked_by_shape() {
        let ok = |v: Value| check_meta(&field(v));
        ok(json!({"name": "r", "type": "integer", "meta": {"interface": "ext:demo.stars", "options": {"max": 5, "deep": {"a": [1]}}}})).unwrap();
        ok(json!({"name": "r", "type": "json", "meta": {"interface": "ext:demo.stars"}})).unwrap();
        for bad in ["ext:demo", "ext:Demo.stars", "ext:demo.Stars", "ext:majan_x.y", "ext:demo.a.b", "ext:demo.x'--"] {
            assert!(ok(json!({"name": "r", "type": "integer", "meta": {"interface": bad}})).is_err(), "{bad}");
        }
        assert!(ok(json!({"name": "r", "type": "integer", "meta": {"interface": "ext:demo.stars", "options": [1]}})).is_err());
        let big = "x".repeat(crate::panel_ext::MAX_OPTIONS_BYTES);
        assert!(ok(json!({"name": "r", "type": "integer", "meta": {"interface": "ext:demo.stars", "options": {"x": big}}})).is_err());
        assert!(ok(json!({"name": "c", "type": "big_integer", "relation": {"kind": "m2o", "collection": "cats"}, "meta": {"interface": "ext:demo.stars"}})).is_err(), "relation");
        assert!(ok(json!({"name": "c", "type": "alias", "relation": {"kind": "o2m", "collection": "cats", "field": "x"}, "meta": {"interface": "ext:demo.stars"}})).is_err(), "relation");
        assert!(ok(json!({"name": "s", "type": "encrypted", "meta": {"interface": "ext:demo.stars"}})).is_err());
        assert!(ok(json!({"name": "s", "type": "string", "translations": {"required": []}, "meta": {"interface": "ext:demo.stars"}})).is_err());
        // Values through an extension interface are checked by type and rules only.
        let f = field(json!({"name": "r", "type": "json", "meta": {"interface": "ext:demo.stars"}}));
        check_value(&f, &json!({"any": "shape"})).unwrap();
    }

    #[test]
    fn values_follow_the_interface() {
        let check = |meta: Value, v: Value| {
            let f = field(json!({"name": "f", "type": "json", "meta": meta}));
            check_value(&f, &v)
        };
        let s = |iface: &str, opts: Value, v: Value| {
            let f = field(
                json!({"name": "f", "type": "string", "meta": {"interface": iface, "options": opts}}),
            );
            check_value(&f, &v)
        };
        s("color", json!({}), json!("#1f8a70")).unwrap();
        assert!(s("color", json!({}), json!("red")).is_err());
        s("slug", json!({}), json!("my-post-2")).unwrap();
        assert!(s("slug", json!({}), json!("My Post")).is_err());
        assert!(s("slug", json!({}), json!("مقال-جديد")).is_err());
        s("slug", json!({"arabic": true}), json!("مقال-جديد-2")).unwrap();
        assert!(s("slug", json!({"arabic": true}), json!("مقال--جديد")).is_err());
        s("icon", json!({}), json!("shopping-cart")).unwrap();
        assert!(s("icon", json!({}), json!("<svg>")).is_err());

        check(json!({"interface": "tags"}), json!(["a", "ب"])).unwrap();
        assert!(check(json!({"interface": "tags"}), json!(["a", "a"])).is_err());
        assert!(check(json!({"interface": "tags"}), json!("a")).is_err());
        assert!(check(json!({"interface": "tags"}), json!([1])).is_err());
        check(json!({"interface": "checkboxes"}), json!(["x", 2])).unwrap();
        assert!(check(json!({"interface": "checkboxes"}), json!([{"x": 1}])).is_err());

        let list = json!({"interface": "list", "options": {"max_items": 2, "fields": [{"name": "label", "kind": "string"}, {"name": "qty", "kind": "number"}, {"name": "on", "kind": "date"}]}});
        check(
            list.clone(),
            json!([{"label": "a", "qty": 2, "on": "2026-12-06"}, {}]),
        )
        .unwrap();
        assert!(
            check(list.clone(), json!([{}, {}, {}])).is_err(),
            "max items"
        );
        assert!(
            check(list.clone(), json!([{"other": 1}])).is_err(),
            "unknown key"
        );
        assert!(
            check(list.clone(), json!([{"qty": "2"}])).is_err(),
            "wrong kind"
        );
        assert!(
            check(list, json!([{"on": "06/12/2026"}])).is_err(),
            "date shape"
        );

        check(
            json!({"interface": "geo_point"}),
            json!({"lat": 24.7, "lng": 46.7}),
        )
        .unwrap();
        assert!(
            check(
                json!({"interface": "geo_point"}),
                json!({"lat": 91, "lng": 0})
            )
            .is_err()
        );
        assert!(
            check(
                json!({"interface": "geo_point"}),
                json!({"lat": 1, "lng": 2, "x": 3})
            )
            .is_err()
        );
        let rt = json!({"interface": "rich_text"});
        check(rt.clone(), json!({"type": "doc", "content": [{"type": "paragraph", "content": [{"type": "text", "text": "x"}]}]})).unwrap();
        assert!(check(rt.clone(), json!("<p>x</p>")).is_err());
        assert!(check(rt, json!({"type": "doc", "content": [{"type": "image", "attrs": {"src": "javascript:x"}}]})).is_err());

        let blocks = json!({"interface": "blocks", "options": {"max_items": 3, "blocks": [
            {"type": "hero", "labels": {"ar": "واجهة"}, "fields": [{"name": "title", "kind": "string"}, {"name": "body", "kind": "rich_text"}]},
            {"type": "divider"}
        ]}});
        check(blocks.clone(), json!([
            {"type": "hero", "id": "b1", "data": {"title": "t", "body": {"type": "doc", "content": []}}},
            {"type": "divider"}
        ])).unwrap();
        for bad in [
            json!([{"type": "ghost"}]),
            json!([{"type": "hero", "data": {"title": 1}}]),
            json!([{"type": "hero", "data": {"other": "x"}}]),
            json!([{"type": "hero", "data": {"body": {"type": "doc", "content": [{"type": "script"}]}}}]),
            json!([{"type": "divider", "html": "<b>"}]),
            json!([{"type": "divider", "id": "a"}, {"type": "divider", "id": "a"}]),
            json!([{"type": "divider"}, {"type": "divider"}, {"type": "divider"}, {"type": "divider"}]),
            json!({"type": "hero"}),
        ] {
            assert!(check(blocks.clone(), bad.clone()).is_err(), "{bad}");
        }

        // Plain JSON takes anything.
        check(json!({"interface": "json"}), json!({"any": [1, 2]})).unwrap();
        check(json!({}), json!("free")).unwrap();
    }
}
