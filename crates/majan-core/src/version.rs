//! Content versions: named drafts of an item, edited without touching the
//! published row, then promoted now or at a set time.
//!
//! A version stores only the fields it changes (`delta`), as the values
//! the item would have. Promoting turns the delta into an ordinary update,
//! so policies, validation and flows apply as for any write. Many-to-many
//! and one-to-many fields live in other tables and are not versioned.
//!
//! The rules here are pure:
//! - `check_key` names a version;
//! - `clean_patch` accepts only fields a version may hold;
//! - `merge` and `overlay` lay a patch over a delta, and a delta over an item
//!   (translations merge locale by locale);
//! - `promote_payload` is the update that publishes a version.

use serde_json::{Map, Value};

use crate::error::{CoreError, CoreResult};
use crate::revision::{Skipped, revert_payload};
use crate::schema::Collection;

/// Most versions one item may have.
pub const MAX_PER_ITEM: usize = 20;
/// Most characters of a version's display name.
pub const MAX_NAME: usize = 100;

/// Columns no version may set.
const FIXED: &[&str] = &["id", "created_at", "updated_at", "tenant_id", "deleted_at"];

fn bad(msg: String) -> CoreError {
    CoreError::InvalidConfig(format!("version: {msg}"))
}

/// A version key: 1 to 64 lower-case letters, digits, `-` or `_`; `main`
/// is the published item itself.
pub fn check_key(key: &str) -> CoreResult<()> {
    let ok = (1..=64).contains(&key.len())
        && key
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-' || b == b'_');
    if !ok || key == "main" {
        return Err(bad(format!(
            "`{key}` is not a version key (lower-case letters, digits, - and _; not main)"
        )));
    }
    Ok(())
}

pub fn check_name(name: &str) -> CoreResult<()> {
    let n = name.trim().chars().count();
    if n == 0 || n > MAX_NAME || name.chars().any(char::is_control) {
        return Err(bad(format!("the name needs 1 to {MAX_NAME} characters")));
    }
    Ok(())
}

/// The fields of `patch` a version may hold: columns of the collection that
/// are not read-only and that `allowed` lets the caller write. Anything
/// else is refused by name.
pub fn clean_patch(
    collection: &Collection,
    patch: &Map<String, Value>,
    allowed: impl Fn(&str) -> bool,
) -> CoreResult<Map<String, Value>> {
    let mut out = Map::new();
    for (key, value) in patch {
        let field = collection
            .find_field(key)
            .filter(|f| !f.is_alias() && !FIXED.contains(&key.as_str()));
        let Some(field) = field else {
            return Err(bad(format!("`{key}` cannot be part of a version")));
        };
        if field.meta.readonly {
            return Err(bad(format!("`{key}` is read-only")));
        }
        if !allowed(key) {
            return Err(CoreError::Forbidden);
        }
        out.insert(key.clone(), value.clone());
    }
    Ok(out)
}

fn is_translated(collection: &Collection, key: &str) -> bool {
    collection
        .find_field(key)
        .is_some_and(|f| f.translations.is_some())
}

/// `base` with `patch` laid over it; translation objects merge per locale.
fn lay(
    collection: &Collection,
    base: &Map<String, Value>,
    patch: &Map<String, Value>,
) -> Map<String, Value> {
    let mut out = base.clone();
    for (key, value) in patch {
        let merged = match (is_translated(collection, key), out.get(key), value) {
            (true, Some(Value::Object(old)), Value::Object(new)) => {
                let mut m = old.clone();
                m.extend(new.iter().map(|(k, v)| (k.clone(), v.clone())));
                Value::Object(m)
            }
            _ => value.clone(),
        };
        out.insert(key.clone(), merged);
    }
    out
}

/// A delta after saving `patch` into it.
pub fn merge(
    collection: &Collection,
    delta: &Map<String, Value>,
    patch: &Map<String, Value>,
) -> Map<String, Value> {
    lay(collection, delta, patch)
}

/// The item as the version shows it: the delta laid over the item's fields.
/// Only keys the item already has are replaced, so a reader never sees a
/// field their read scope left out; an expanded relation stays as read.
pub fn overlay(
    collection: &Collection,
    item: &Map<String, Value>,
    delta: &Map<String, Value>,
) -> Map<String, Value> {
    let shown: Map<String, Value> = delta
        .iter()
        .filter(|(k, _)| match item.get(*k) {
            None => false,
            Some(Value::Object(_)) => is_translated(collection, k),
            Some(_) => true,
        })
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect();
    lay(collection, item, &shown)
}

/// The update that publishes a version over `current` (the stored row):
/// only fields that still exist, are writable, allowed and different.
pub fn promote_payload(
    collection: &Collection,
    delta: &Map<String, Value>,
    current: &Map<String, Value>,
    allowed: impl Fn(&str) -> bool,
) -> (Map<String, Value>, Vec<(String, Skipped)>) {
    let target = lay(collection, current, delta);
    revert_payload(collection, &target, current, allowed)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn obj(v: Value) -> Map<String, Value> {
        v.as_object().unwrap().clone()
    }

    fn posts() -> Collection {
        serde_json::from_value(json!({"name": "posts", "fields": [
            {"name": "title", "type": "string"},
            {"name": "views", "type": "integer", "meta": {"readonly": true}},
            {"name": "secret", "type": "string"},
            {"name": "label", "type": "string", "translations": {}},
            {"name": "author", "type": "big_integer", "relation": {"kind": "m2o", "collection": "users"}},
            {"name": "tags", "type": "alias", "relation": {"kind": "m2m", "collection": "tags"}}
        ]}))
        .unwrap()
    }

    #[test]
    fn keys_and_names() {
        assert!(check_key("draft-2").is_ok());
        for k in ["", "main", "Draft", "a b", &"x".repeat(65)] {
            assert!(check_key(k).is_err(), "{k}");
        }
        assert!(check_name("مسودة الصيف").is_ok());
        assert!(check_name("  ").is_err());
    }

    #[test]
    fn patches_hold_writable_columns_only() {
        let c = posts();
        let p = clean_patch(
            &c,
            &obj(json!({"title": "t", "label": {"ar": "أ"}, "author": 2})),
            |_| true,
        )
        .unwrap();
        assert_eq!(p.len(), 3);
        for bad in [
            json!({"views": 1}),
            json!({"tags": [1]}),
            json!({"id": 9}),
            json!({"ghost": 1}),
            json!({"tenant_id": 2}),
        ] {
            assert!(
                clean_patch(&c, &obj(bad.clone()), |_| true).is_err(),
                "{bad}"
            );
        }
        assert!(matches!(
            clean_patch(&c, &obj(json!({"secret": "x"})), |f| f != "secret"),
            Err(CoreError::Forbidden)
        ));
    }

    #[test]
    fn merge_overlay_and_promote() {
        let c = posts();
        let d = merge(
            &c,
            &obj(json!({"label": {"ar": "أ"}, "title": "a"})),
            &obj(json!({"label": {"en": "a"}, "title": "b"})),
        );
        assert_eq!(
            d,
            obj(json!({"label": {"ar": "أ", "en": "a"}, "title": "b"}))
        );

        let item = obj(
            json!({"id": 1, "title": "old", "label": {"ar": "قديم", "fr": "vieux"}, "author": {"id": 2, "name": "x"}}),
        );
        let shown = overlay(
            &c,
            &item,
            &obj(json!({"title": "new", "label": {"ar": "جديد"}, "author": 3, "secret": "s"})),
        );
        assert_eq!(shown["title"], "new");
        assert_eq!(shown["label"], json!({"ar": "جديد", "fr": "vieux"}));
        assert_eq!(
            shown["author"],
            json!({"id": 2, "name": "x"}),
            "expanded relation kept"
        );
        assert!(
            !shown.contains_key("secret"),
            "a field the read left out stays out"
        );

        let current = obj(
            json!({"id": 1, "title": "old", "label": {"ar": "قديم", "fr": "vieux"}, "secret": "s"}),
        );
        let delta = obj(json!({"title": "new", "label": {"ar": "جديد"}, "secret": "t"}));
        let (payload, skipped) = promote_payload(&c, &delta, &current, |f| f != "secret");
        assert_eq!(
            payload,
            obj(json!({"title": "new", "label": {"ar": "جديد", "fr": "vieux"}}))
        );
        assert_eq!(skipped, vec![("secret".to_string(), Skipped::Forbidden)]);
        let (payload, _) = promote_payload(&c, &obj(json!({"title": "old"})), &current, |_| true);
        assert!(payload.is_empty(), "nothing when the item already matches");
    }
}
