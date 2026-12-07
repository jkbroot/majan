//! Encrypted fields (`FieldType::Encrypted`).
//!
//! A value is sealed by a [`Sealer`] when it is bound in an insert or update,
//! so the column only ever holds ciphertext; a compiler without a sealer
//! refuses to write one. Reads give ciphertext back and the server opens it
//! with [`reveal`]; a value that does not open reads as `null`, never as the
//! stored text.
//!
//! Ciphertext says nothing about the value, so these fields can never be
//! filtered (except `_null` / `_nnull`), sorted, searched or aggregated, and
//! [`check`] refuses model settings that would compare or copy them: unique,
//! default, translations, form conditions on them, preview placeholders,
//! archive or default sort, drafts (versioning) and adopted tables.

use serde_json::{Map, Value};

use crate::ddl::Catalog;
use crate::error::{CoreError, CoreResult};
use crate::schema::{Collection, FieldType};

/// What audit and flow payloads show instead of an encrypted value.
pub const MASK: &str = "[encrypted]";

/// Seals plain text before it is stored (the server uses the app key).
pub trait Sealer: Send + Sync {
    fn seal(&self, plain: &str) -> CoreResult<String>;
}

fn bad(m: String) -> CoreError {
    CoreError::InvalidConfig(m)
}

/// The encrypted fields of a collection.
pub fn fields(c: &Collection) -> impl Iterator<Item = &str> {
    c.fields
        .iter()
        .filter(|f| f.kind == FieldType::Encrypted)
        .map(|f| f.name.as_str())
}

pub fn is_encrypted(c: &Collection, field: &str) -> bool {
    c.find_field(field).is_some_and(|f| f.kind == FieldType::Encrypted)
}

/// Refuses model settings that would compare, copy or expose sealed values.
pub fn check(c: &Collection) -> CoreResult<()> {
    let sealed: Vec<&str> = fields(c).collect();
    if sealed.is_empty() {
        return Ok(());
    }
    for f in c.fields.iter().filter(|f| f.kind == FieldType::Encrypted) {
        let name = f.name.as_str();
        if f.unique {
            return Err(bad(format!("encrypted field `{name}` cannot be unique")));
        }
        if f.default.is_some() {
            return Err(bad(format!("encrypted field `{name}` cannot have a default")));
        }
        if f.translations.is_some() {
            return Err(bad(format!("encrypted field `{name}` cannot be translatable")));
        }
        if f.relation.is_some() {
            return Err(bad(format!("encrypted field `{name}` cannot be a relation")));
        }
    }
    if c.is_adopted() {
        return Err(bad("an adopted table cannot have encrypted fields".into()));
    }
    if c.meta.versioning {
        return Err(bad("drafts (versioning) cannot be used with encrypted fields".into()));
    }
    for f in &c.fields {
        if let Some(cond) = f
            .meta
            .conditions
            .iter()
            .find(|k| sealed.contains(&k.when.field.as_str()))
        {
            return Err(bad(format!(
                "a condition of `{}` cannot depend on encrypted field `{}`",
                f.name, cond.when.field
            )));
        }
    }
    if let Some(s) = &c.meta.sort_field {
        if sealed.contains(&s.trim_start_matches('-')) {
            return Err(bad(format!("encrypted field `{s}` cannot be the sort")));
        }
    }
    Ok(())
}

/// Opens every encrypted value in `value` (a row, a list of rows, or an
/// object with `data`), following relation expansions through the catalog.
/// A value that does not open becomes `null`.
pub fn reveal(catalog: &Catalog, collection: &str, value: &mut Value, open: &dyn Fn(&str) -> Option<String>) {
    walk(catalog, collection, value, open, 0);
}

fn walk(catalog: &Catalog, collection: &str, value: &mut Value, open: &dyn Fn(&str) -> Option<String>, depth: usize) {
    // Only relation levels count; reads nest at most MAX_RELATION_DEPTH.
    if depth > 2 * crate::query::MAX_RELATION_DEPTH {
        return;
    }
    let Some(c) = catalog.get(collection) else {
        return;
    };
    match value {
        Value::Array(rows) => {
            for r in rows {
                walk(catalog, collection, r, open, depth);
            }
        }
        Value::Object(row) => {
            for f in &c.fields {
                let Some(v) = row.get_mut(f.name.as_str()) else {
                    continue;
                };
                if f.kind == FieldType::Encrypted {
                    *v = match v.as_str() {
                        Some(s) => open(s).map(Value::String).unwrap_or(Value::Null),
                        None => Value::Null,
                    };
                } else if let Some(r) = &f.relation {
                    if matches!(v, Value::Object(_) | Value::Array(_)) {
                        let target = r.related().as_str().to_owned();
                        walk(catalog, &target, v, open, depth + 1);
                    }
                }
            }
        }
        _ => {}
    }
}

/// Removes every encrypted field from `value` (a row or a list of rows),
/// following relation expansions like [`reveal`]: for readers that must
/// never see them, plain or sealed (panel extensions).
pub fn strip(catalog: &Catalog, collection: &str, value: &mut Value) {
    strip_at(catalog, collection, value, 0);
}

fn strip_at(catalog: &Catalog, collection: &str, value: &mut Value, depth: usize) {
    if depth > 2 * crate::query::MAX_RELATION_DEPTH {
        return;
    }
    let Some(c) = catalog.get(collection) else {
        return;
    };
    match value {
        Value::Array(rows) => {
            for r in rows {
                strip_at(catalog, collection, r, depth);
            }
        }
        Value::Object(row) => {
            for f in &c.fields {
                if f.kind == FieldType::Encrypted {
                    row.remove(f.name.as_str());
                } else if let Some(r) = &f.relation
                    && let Some(v) = row.get_mut(f.name.as_str())
                    && matches!(v, Value::Object(_) | Value::Array(_))
                {
                    let target = r.related().as_str().to_owned();
                    strip_at(catalog, &target, v, depth + 1);
                }
            }
        }
        _ => {}
    }
}

/// Opens the encrypted values of a stored row (e.g. a revision snapshot)
/// so they can be written again as plain text.
pub fn open_row(c: &Collection, row: &mut Map<String, Value>, open: &dyn Fn(&str) -> Option<String>) {
    for name in fields(c) {
        if let Some(v) = row.get_mut(name) {
            *v = v.as_str().and_then(open).map(Value::String).unwrap_or(Value::Null);
        }
    }
}

/// Opens every value of a map (a revision delta's `from` and `to`).
pub fn open_row_values(map: &mut Map<String, Value>, open: &dyn Fn(&str) -> Option<String>) {
    for v in map.values_mut() {
        *v = v.as_str().and_then(open).map(Value::String).unwrap_or(Value::Null);
    }
}

/// Removes delta entries of encrypted fields whose opened `from` and `to`
/// are equal: sealing the same text twice gives different ciphertext.
pub fn drop_unchanged(c: &Collection, delta: &mut Map<String, Value>, open: &dyn Fn(&str) -> Option<String>) {
    for name in fields(c) {
        let same = delta.get(name).is_some_and(|d| {
            let side = |k: &str| d.get(k).and_then(Value::as_str).map(open);
            let (from, to) = (side("from"), side("to"));
            from.is_some() && from == to && !matches!(from, Some(None))
        });
        if same {
            delta.remove(name);
        }
    }
}

/// Replaces encrypted values in a write payload with [`MASK`], for audit
/// rows and flow payloads.
pub fn mask(c: &Collection, payload: &mut Map<String, Value>) {
    for name in fields(c) {
        if let Some(v) = payload.get_mut(name) {
            if !v.is_null() {
                *v = Value::String(MASK.into());
            }
        }
    }
}

/// Takes the encrypted values out of a payload (to keep them away from
/// flows); put them back with `extend`.
pub fn take(c: &Collection, payload: &mut Map<String, Value>) -> Map<String, Value> {
    let mut out = Map::new();
    for name in fields(c) {
        if let Some(v) = payload.remove(name) {
            out.insert(name.to_owned(), v);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn coll() -> Collection {
        serde_json::from_value(json!({
            "name": "people",
            "fields": [
                {"name": "name", "type": "string"},
                {"name": "secret", "type": "encrypted", "nullable": true},
                {"name": "team", "type": "big_integer", "nullable": true, "relation": {"kind": "m2o", "collection": "teams"}}
            ]
        }))
        .unwrap()
    }

    fn teams() -> Collection {
        serde_json::from_value(json!({
            "name": "teams",
            "fields": [{"name": "code", "type": "encrypted"}]
        }))
        .unwrap()
    }

    #[test]
    fn check_refuses_settings_that_compare_or_copy() {
        assert!(check(&coll()).is_ok());
        let mut c = coll();
        c.fields[1].unique = true;
        assert!(check(&c).is_err());
        let mut c = coll();
        c.fields[1].default = Some(json!("x"));
        assert!(check(&c).is_err());
        let mut c = coll();
        c.meta.versioning = true;
        assert!(check(&c).is_err());
        let mut c = coll();
        c.meta.sort_field = Some("-secret".into());
        assert!(check(&c).is_err());
        let mut c = coll();
        c.fields[0].meta.conditions =
            serde_json::from_value(json!([{"when": {"field": "secret", "op": "not_empty"}, "hidden": true}])).unwrap();
        assert!(check(&c).is_err());
    }

    #[test]
    fn reveal_opens_nested_rows_and_nulls_failures() {
        let mut cat = Catalog::new();
        cat.insert("people".into(), coll());
        cat.insert("teams".into(), teams());
        let open = |s: &str| s.strip_prefix("sealed:").map(str::to_owned);
        let mut v = json!([
            {"id": 1, "name": "a", "secret": "sealed:one", "team": {"id": 2, "code": "sealed:two"}},
            {"id": 3, "secret": "tampered", "team": 4}
        ]);
        reveal(&cat, "people", &mut v, &open);
        assert_eq!(v[0]["secret"], "one");
        assert_eq!(v[0]["team"]["code"], "two");
        assert_eq!(v[1]["secret"], Value::Null);
        assert_eq!(v[1]["team"], 4);
    }

    #[test]
    fn strip_removes_nested_encrypted_fields() {
        let mut cat = Catalog::new();
        cat.insert("people".into(), coll());
        cat.insert("teams".into(), teams());
        let mut v = json!([
            {"id": 1, "name": "a", "secret": "sealed:one", "team": {"id": 2, "code": "sealed:two"}},
            {"id": 3, "secret": null, "team": 4}
        ]);
        strip(&cat, "people", &mut v);
        assert_eq!(v, json!([{"id": 1, "name": "a", "team": {"id": 2}}, {"id": 3, "team": 4}]));
        let mut one = json!({"id": 1, "secret": "x"});
        strip(&cat, "people", &mut one);
        assert_eq!(one, json!({"id": 1}));
    }

    struct Fake;
    impl Sealer for Fake {
        fn seal(&self, plain: &str) -> CoreResult<String> {
            Ok(format!("sealed:{}", plain.len()))
        }
    }

    #[test]
    fn compiler_seals_writes_and_refuses_comparisons() {
        use crate::dialect::Postgres;
        use crate::permission::AccessScope;
        use crate::query::{Compiler, ReadQuery};
        let c = coll();
        let full = AccessScope::full();
        let row = json!({"name": "a", "secret": "canary-123"})
            .as_object()
            .unwrap()
            .clone();
        // No sealer: never stored as plain text.
        let refused = Compiler::new(&Postgres, &c).insert(&row, &full).unwrap_err();
        assert!(refused.to_string().contains("encrypted"), "{refused}");
        assert!(Compiler::new(&Postgres, &c).update(1, &row, &full).is_err());
        let out = Compiler::new(&Postgres, &c)
            .with_sealer(&Fake)
            .insert(&row, &full)
            .unwrap();
        assert!(out.binds.contains(&json!("sealed:10")));
        assert!(!out.binds.iter().any(|b| b.to_string().contains("canary")));
        let out = Compiler::new(&Postgres, &c)
            .with_sealer(&Fake)
            .update(1, &row, &full)
            .unwrap();
        assert!(out.binds.contains(&json!("sealed:10")));
        let null = json!({"secret": null}).as_object().unwrap().clone();
        assert!(Compiler::new(&Postgres, &c).update(1, &null, &full).is_ok());

        let q = |v: Value| -> ReadQuery { serde_json::from_value(v).unwrap() };
        for f in [
            json!({"secret": {"_eq": "x"}}),
            json!({"secret": {"_contains": "x"}}),
            json!({"secret": {"_in": ["x"]}}),
            json!({"secret": {"_starts_with": "x"}}),
        ] {
            assert!(
                Compiler::new(&Postgres, &c)
                    .select(&q(json!({"filter": f})), &full)
                    .is_err()
            );
        }
        assert!(
            Compiler::new(&Postgres, &c)
                .select(&q(json!({"filter": {"secret": {"_nnull": true}}})), &full)
                .is_ok()
        );
        assert!(
            Compiler::new(&Postgres, &c)
                .select(&q(json!({"sort": ["secret"]})), &full)
                .is_err()
        );
        let search = Compiler::new(&Postgres, &c)
            .select(&q(json!({"search": "x"})), &full)
            .unwrap();
        assert!(!search.sql.contains("\"secret\" "), "{}", search.sql);
    }

    #[test]
    fn drop_unchanged_compares_opened_values() {
        let c = coll();
        let open = |s: &str| s.split_once(':').map(|(_, p)| p.to_owned());
        let mut d = json!({
            "secret": {"from": "a:same", "to": "b:same"},
            "name": {"from": "x", "to": "y"}
        })
        .as_object()
        .unwrap()
        .clone();
        drop_unchanged(&c, &mut d, &open);
        assert!(!d.contains_key("secret") && d.contains_key("name"));
        let mut d = json!({"secret": {"from": "a:one", "to": "b:two"}})
            .as_object()
            .unwrap()
            .clone();
        drop_unchanged(&c, &mut d, &open);
        assert!(d.contains_key("secret"));
        // Unopenable on both sides is still a change.
        let mut d = json!({"secret": {"from": "bad", "to": "worse"}})
            .as_object()
            .unwrap()
            .clone();
        drop_unchanged(&c, &mut d, &open);
        assert!(d.contains_key("secret"));
    }

    #[test]
    fn mask_and_take() {
        let c = coll();
        let mut p = json!({"name": "a", "secret": "plain"}).as_object().unwrap().clone();
        let mut m = p.clone();
        mask(&c, &mut m);
        assert_eq!(m["secret"], MASK);
        let taken = take(&c, &mut p);
        assert_eq!(taken["secret"], "plain");
        assert!(!p.contains_key("secret"));
    }
}
