//! TypeScript declarations generated from the data model, for typed clients
//! (`createClient<Schema>()` in `@majan/sdk`).
//!
//! The output describes items as reads return them:
//! - `id`, `created_at` and `updated_at` are always there;
//! - an m2o field holds the related id, or the related item when requested
//!   as `field.*`;
//! - o2m and m2m fields are present only when requested, as ids or items;
//! - a translatable field is a string when read with `?locale=xx`, and an
//!   object of translations per locale otherwise (or with `?locale=*`);
//! - decimals are JSON numbers (reads go through `json_agg`).
//!
//! The built-in files collection gets an interface when present (file fields
//! point at it) but stays out of `Schema`, because the items API refuses it.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write;

use serde_json::Value;

use crate::ddl::Catalog;
use crate::schema::{Collection, Field, FieldType, Relation, is_system_collection};

/// Names the output declares itself or relies on, never used for a collection.
const RESERVED: &[&str] = &[
    "Schema",
    "Record",
    "Array",
    "Date",
    "Object",
    "String",
    "Number",
    "Boolean",
    "Partial",
    "Promise",
    "Map",
    "Set",
    "Error",
    "Function",
    "Symbol",
    "Json",
    "Unknown",
    "Any",
    "Never",
    "Null",
    "Undefined",
];

fn pascal(name: &str) -> String {
    name.split('_')
        .filter(|p| !p.is_empty())
        .map(|p| {
            let mut c = p.chars();
            c.next()
                .map(|f| f.to_uppercase().collect::<String>() + c.as_str())
                .unwrap_or_default()
        })
        .collect()
}

/// A unique interface name per collection (`order_items` → `OrderItem`),
/// assigned in catalog (name) order.
fn type_names(catalog: &Catalog) -> BTreeMap<String, String> {
    let mut used: BTreeSet<String> = RESERVED.iter().map(|s| (*s).to_owned()).collect();
    let mut names = BTreeMap::new();
    for c in catalog.values() {
        let raw = c.name.as_str();
        let mut base = if raw == crate::schema::FILES {
            "MajanFile".to_owned()
        } else {
            pascal(&crate::naming::singular(raw))
        };
        // An identifier may not start with a digit (`x_1` gives `X1`, fine; `_1` gives `1`).
        if base.is_empty() || base.starts_with(|c: char| c.is_ascii_digit()) {
            base = format!("Item{base}");
        }
        let mut name = base.clone();
        let mut n = 2;
        while used.contains(&name) {
            name = format!("{base}{n}");
            n += 1;
        }
        used.insert(name.clone());
        names.insert(raw.to_owned(), name);
    }
    names
}

/// A property key: bare when it is a plain identifier, quoted otherwise.
fn key(name: &str) -> String {
    let plain = name.chars().enumerate().all(|(i, c)| {
        c == '_' || c == '$' || c.is_ascii_alphabetic() || (i > 0 && c.is_ascii_digit())
    });
    if plain && !name.is_empty() {
        name.to_owned()
    } else {
        Value::String(name.to_owned()).to_string()
    }
}

/// A JSDoc block from free text: `*/` cannot end it early, lines stay lines.
fn jsdoc(out: &mut String, indent: &str, text: &str) {
    let lines: Vec<String> = text
        .lines()
        .map(|l| l.trim_end().replace("*/", "*\\/"))
        .collect();
    if lines.iter().all(|l| l.trim().is_empty()) {
        return;
    }
    let _ = writeln!(out, "{indent}/**");
    for l in lines {
        if l.is_empty() {
            let _ = writeln!(out, "{indent} *");
        } else {
            let _ = writeln!(out, "{indent} * {l}");
        }
    }
    let _ = writeln!(out, "{indent} */");
}

/// English text when present, otherwise the first locale's.
fn pick(texts: &BTreeMap<String, String>) -> Option<&str> {
    let filled = |t: &&String| !t.trim().is_empty();
    texts
        .get("en")
        .filter(filled)
        .or_else(|| texts.values().find(filled))
        .map(String::as_str)
}

fn scalar(kind: FieldType) -> &'static str {
    match kind {
        FieldType::String
        | FieldType::Text
        | FieldType::Encrypted
        | FieldType::Uuid
        | FieldType::Date
        | FieldType::DateTime => "string",
        FieldType::Integer | FieldType::BigInteger | FieldType::Decimal => "number",
        FieldType::Boolean => "boolean",
        FieldType::Json | FieldType::Alias => "unknown",
    }
}

/// A literal union of the allowed choices, when every choice is a string or number.
fn choices(values: &[Value]) -> Option<String> {
    if values.is_empty() || !values.iter().all(|v| v.is_string() || v.is_number()) {
        return None;
    }
    let mut seen = BTreeSet::new();
    let parts: Vec<String> = values
        .iter()
        .map(Value::to_string)
        .filter(|s| seen.insert(s.clone()))
        .collect();
    Some(parts.join(" | "))
}

/// The TypeScript type of a field as reads return it, and whether it is optional.
fn field_type(f: &Field, names: &BTreeMap<String, String>) -> (String, bool) {
    let target = |c: &str| names.get(c).cloned();
    match &f.relation {
        Some(Relation::M2o { collection, .. }) => {
            let t = match target(collection.as_str()) {
                Some(t) => format!("number | {t}"),
                None => "number".to_owned(),
            };
            (if f.nullable { format!("{t} | null") } else { t }, false)
        }
        Some(Relation::O2m { collection, .. } | Relation::M2m { collection, .. }) => {
            let t = match target(collection.as_str()) {
                Some(t) => format!("number[] | {t}[]"),
                None => "number[]".to_owned(),
            };
            (t, true)
        }
        None => {
            let t = if f.translations.is_some() {
                "string | { [locale: string]: string | null }".to_owned()
            } else if f.kind == FieldType::Json && !f.rules.choices.is_empty() {
                // A JSON field with choices is a list of them (checkboxes, tags).
                choices(&f.rules.choices)
                    .map_or_else(|| "unknown[]".to_owned(), |u| format!("({u})[]"))
            } else if f.kind != FieldType::Json {
                choices(&f.rules.choices)
                    .filter(|_| f.kind.is_textual() || f.kind.is_numeric())
                    .unwrap_or_else(|| scalar(f.kind).to_owned())
            } else {
                scalar(f.kind).to_owned()
            };
            (if f.nullable { format!("{t} | null") } else { t }, false)
        }
    }
}

fn interface(out: &mut String, c: &Collection, names: &BTreeMap<String, String>) {
    let mut doc = format!("`{}`", c.name);
    if let Some(l) = pick(&c.labels) {
        doc = format!("{l} ({doc})");
    }
    if let Some(n) = pick(&c.meta.notes) {
        doc = format!("{doc}\n\n{n}");
    }
    jsdoc(out, "", &doc);
    let _ = writeln!(out, "export interface {} {{", names[c.name.as_str()]);
    let _ = writeln!(out, "  id: number");
    for f in &c.fields {
        if let Some(n) = pick(&f.meta.notes) {
            jsdoc(out, "  ", n);
        }
        let (t, optional) = field_type(f, names);
        let q = if optional { "?" } else { "" };
        let _ = writeln!(out, "  {}{q}: {t}", key(f.name.as_str()));
    }
    // User tables have NOT NULL timestamps; system tables use nullable ones.
    let stamp = if is_system_collection(c.name.as_str()) {
        "string | null"
    } else {
        "string"
    };
    let _ = writeln!(out, "  created_at: {stamp}");
    let _ = writeln!(out, "  updated_at: {stamp}");
    let _ = writeln!(out, "}}\n");
}

/// TypeScript declarations for every collection, plus the `Schema` map of the
/// collections the items API serves.
pub fn typescript(catalog: &Catalog) -> String {
    let names = type_names(catalog);
    let mut out = String::from(
        "// Generated by Majan from the data model. Do not edit: run `majan types:generate` again.\n\
         //\n\
         // Translated fields are a string when read with `?locale=xx`, and an object\n\
         // of translations per locale otherwise. Relations hold ids, or the related\n\
         // items when requested (`fields=author.*`); o2m and m2m fields are present\n\
         // only when requested.\n\n",
    );
    for c in catalog.values() {
        interface(&mut out, c, &names);
    }
    let _ = writeln!(out, "/** Collections served by `/items/{{collection}}`. */");
    let _ = writeln!(out, "export interface Schema {{");
    for c in catalog
        .values()
        .filter(|c| !is_system_collection(c.name.as_str()))
    {
        let _ = writeln!(
            out,
            "  {}: {}",
            key(c.name.as_str()),
            names[c.name.as_str()]
        );
    }
    let _ = writeln!(out, "}}");
    out
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::schema::{files_collection, sample_catalog};

    fn catalog(v: Value) -> Catalog {
        let cs: Vec<Collection> = serde_json::from_value(v).unwrap();
        cs.into_iter().map(|c| (c.name.to_string(), c)).collect()
    }

    #[test]
    fn blog_types() {
        let mut cat = sample_catalog();
        cat.insert(crate::schema::FILES.into(), files_collection());
        let ts = typescript(&cat);
        assert!(
            ts.contains("export interface Post {\n  id: number\n"),
            "{ts}"
        );
        assert!(ts.contains("  title: string\n"));
        assert!(ts.contains("  status: \"draft\" | \"published\"\n"));
        assert!(ts.contains("  slug: string | null\n"));
        assert!(ts.contains("  author: number | Author | null\n"));
        assert!(ts.contains("  tags?: number[] | Tag[]\n"));
        assert!(ts.contains("  comments?: number[] | Comment[]\n"));
        assert!(ts.contains("  created_at: string\n  updated_at: string\n}"));
        assert!(ts.contains("export interface MajanFile {"));
        assert!(ts.contains("  size: number\n"));
        let schema = ts.split("export interface Schema {").nth(1).unwrap();
        assert!(schema.contains("  posts: Post\n"));
        assert!(schema.contains("  authors: Author\n"));
        assert!(
            !schema.contains("majan_files"),
            "system collections are not items"
        );
    }

    #[test]
    fn maps_every_type() {
        let cat = catalog(json!([{"name": "things", "fields": [
            {"name": "s", "type": "string"},
            {"name": "t", "type": "text", "nullable": true},
            {"name": "i", "type": "integer"},
            {"name": "b", "type": "big_integer"},
            {"name": "d", "type": "decimal"},
            {"name": "ok", "type": "boolean"},
            {"name": "day", "type": "date"},
            {"name": "at", "type": "date_time"},
            {"name": "j", "type": "json", "nullable": true},
            {"name": "u", "type": "uuid"},
            {"name": "level", "type": "integer", "rules": {"choices": [1, 2, 2]}},
            {"name": "topics", "type": "json", "rules": {"choices": ["news", "sport"]}},
            {"name": "name", "type": "string", "nullable": true, "translations": {}}
        ]}]));
        let ts = typescript(&cat);
        for line in [
            "  s: string\n",
            "  t: string | null\n",
            "  i: number\n",
            "  b: number\n",
            "  d: number\n",
            "  ok: boolean\n",
            "  day: string\n",
            "  at: string\n",
            "  j: unknown | null\n",
            "  u: string\n",
            "  level: 1 | 2\n",
            "  topics: (\"news\" | \"sport\")[]\n",
            "  name: string | { [locale: string]: string | null } | null\n",
        ] {
            assert!(ts.contains(line), "missing {line:?} in\n{ts}");
        }
    }

    #[test]
    fn names_never_collide() {
        let cat = catalog(json!([
            {"name": "a_b", "fields": []},
            {"name": "a__b", "fields": []},
            {"name": "schema", "fields": []},
            {"name": "record", "fields": []},
            {"name": "date", "fields": []},
            {"name": "_posts", "fields": []},
            {"name": "posts", "fields": []},
            {"name": "post", "fields": []}
        ]));
        let names = type_names(&cat);
        let set: BTreeSet<_> = names.values().collect();
        assert_eq!(set.len(), names.len(), "{names:?}");
        assert_eq!(names["schema"], "Schema2");
        assert_eq!(names["record"], "Record2");
        assert_eq!(names["date"], "Date2");
        assert!(names.values().all(|n| !RESERVED.contains(&n.as_str())));
        let ts = typescript(&cat);
        assert_eq!(ts.matches("export interface Schema {").count(), 1);
        assert!(ts.contains("  schema: Schema2\n"));
    }

    #[test]
    fn notes_cannot_break_out_of_comments() {
        let cat = catalog(json!([{"name": "posts", "labels": {"en": "Posts"},
        "meta": {"notes": {"en": "Blog */ posts"}},
        "fields": [
            {"name": "title", "type": "string", "meta": {"notes": {"ar": "العنوان", "en": "Shown */ first\nsecond line"}}},
            {"name": "body", "type": "text", "meta": {"notes": {"ar": "النص"}}}
        ]}]));
        let ts = typescript(&cat);
        assert!(
            ts.contains(
                "/**\n * Posts (`posts`)\n *\n * Blog *\\/ posts\n */\nexport interface Post {"
            ),
            "{ts}"
        );
        assert!(
            ts.contains("  /**\n   * Shown *\\/ first\n   * second line\n   */\n  title: string\n"),
            "{ts}"
        );
        assert!(ts.contains("   * النص\n"), "falls back to another locale");
        let blank = catalog(
            json!([{"name": "posts", "labels": {"ar": "المقالات", "en": " "}, "fields": [
                {"name": "title", "type": "string", "meta": {"notes": {"ar": "العنوان", "en": ""}}}
            ]}]),
        );
        let ts = typescript(&blank);
        assert!(ts.contains(" * المقالات (`posts`)\n"), "{ts}");
        assert!(
            ts.contains("   * العنوان\n"),
            "a blank English text falls back"
        );
        // The only comment terminators are the ones the generator wrote.
        let opens = ts.matches("/**").count();
        assert_eq!(ts.matches("*/").count(), opens);
    }

    #[test]
    fn missing_relation_targets_are_ids() {
        let cat = catalog(json!([{"name": "posts", "fields": [
            {"name": "owner", "type": "big_integer", "relation": {"kind": "m2o", "collection": "gone"}},
            {"name": "tags", "type": "alias", "relation": {"kind": "m2m", "collection": "gone"}}
        ]}]));
        let ts = typescript(&cat);
        assert!(ts.contains("  owner: number\n"));
        assert!(ts.contains("  tags?: number[]\n"));
    }

    #[test]
    fn quotes_odd_keys() {
        assert_eq!(key("title"), "title");
        assert_eq!(key("_x1"), "_x1");
        assert_eq!(key("1x"), "\"1x\"");
        assert_eq!(key("a-b"), "\"a-b\"");
        assert_eq!(key("a\"b"), "\"a\\\"b\"");
    }
}
