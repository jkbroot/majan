//! Item revisions: what changed in each write, and what a revert writes.
//!
//! Every create, update and delete of a user collection item stores a
//! revision with the item's full column values after the write (`data`,
//! before it for a delete) and the changed fields with their old and new
//! values (`delta`). Many-to-many links are stored as the sorted ids of the
//! related items (read from the junction table, see [`link_fields`]), and a
//! revert writes them back like any other field.
//!
//! The rules here are pure:
//! - `delta` compares two snapshots, ignoring bookkeeping columns;
//! - `visible` drops what the reader may not read;
//! - `revert_payload` turns a revision back into an update that only touches
//!   fields that still exist, are writable and differ from the current item.

use serde_json::{Map, Value, json};

use crate::schema::Collection;

/// Columns that change on every write or never change; not part of a delta.
const IGNORED: &[&str] = &["id", "created_at", "updated_at"];

/// Most revisions one listing returns.
pub const MAX_PAGE: u32 = 100;

/// The changed fields between two snapshots: `{field: {"from": a, "to": b}}`.
/// A missing snapshot (before a create, after a delete) counts as all null.
pub fn delta(before: Option<&Map<String, Value>>, after: Option<&Map<String, Value>>) -> Map<String, Value> {
    let empty = Map::new();
    let (b, a) = (before.unwrap_or(&empty), after.unwrap_or(&empty));
    let mut keys: Vec<&String> = b.keys().chain(a.keys()).collect();
    keys.sort();
    keys.dedup();
    keys.into_iter()
        .filter(|k| !IGNORED.contains(&k.as_str()))
        .filter_map(|k| {
            let from = b.get(k).unwrap_or(&Value::Null);
            let to = a.get(k).unwrap_or(&Value::Null);
            (from != to).then(|| (k.clone(), json!({"from": from, "to": to})))
        })
        .collect()
}

/// The many-to-many fields of a collection with their junction table:
/// `(field, junction, here, there)`.
pub fn link_fields(collection: &Collection) -> Vec<(&str, &str, &str, &str)> {
    collection
        .fields
        .iter()
        .filter_map(|f| {
            let (j, h, t) = f.relation.as_ref()?.junction()?;
            Some((f.name.as_str(), j.as_str(), h.as_str(), t.as_str()))
        })
        .collect()
}

/// Keeps only the keys the reader may read.
pub fn visible(map: &Map<String, Value>, can_read: impl Fn(&str) -> bool) -> Map<String, Value> {
    map.iter()
        .filter(|(k, _)| k.as_str() == "id" || can_read(k))
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect()
}

/// Why a field of a revision is not written back.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Skipped {
    /// The field no longer exists (or is no longer a column).
    Gone,
    /// Read-only in the data model.
    ReadOnly,
    /// The caller may not read or write it.
    Forbidden,
    /// The workflow state: it moves only along transitions, never back with
    /// a revert.
    Workflow,
}

/// Two translation objects that differ only by locales set to null.
fn same_translations(a: Option<&Value>, b: &Value) -> bool {
    let (Some(Value::Object(a)), Value::Object(b)) = (a, b) else {
        return false;
    };
    let set = |m: &Map<String, Value>| -> Map<String, Value> {
        m.iter()
            .filter(|(_, v)| !v.is_null())
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect()
    };
    set(a) == set(b)
}

/// The update that brings `current` back to `target` (a revision's `data`).
/// Returns the payload and the fields left out, with the reason.
pub fn revert_payload(
    collection: &Collection,
    target: &Map<String, Value>,
    current: &Map<String, Value>,
    allowed: impl Fn(&str) -> bool,
) -> (Map<String, Value>, Vec<(String, Skipped)>) {
    let mut payload = Map::new();
    let mut skipped = Vec::new();
    for (key, value) in target {
        if IGNORED.contains(&key.as_str()) || key == "deleted_at" {
            continue;
        }
        // Columns and many-to-many links; one-to-many lists live on the
        // other items' rows.
        let field = collection
            .find_field(key)
            .filter(|f| !f.is_alias() || f.relation.as_ref().is_some_and(|r| r.junction().is_some()));
        // Translations are written as a patch that merges locales: clear the
        // locales added since, so the field comes back exactly as it was.
        let value = &match (field.and_then(|f| f.translations.as_ref()), value, current.get(key)) {
            (Some(_), Value::Object(old), Some(Value::Object(now))) => {
                let mut full = old.clone();
                for locale in now.keys().filter(|l| !old.contains_key(*l)) {
                    full.insert(locale.clone(), Value::Null);
                }
                Value::Object(full)
            }
            _ => value.clone(),
        };
        if current.get(key) == Some(value) || same_translations(current.get(key), value) {
            continue;
        }
        let Some(field) = field else {
            skipped.push((key.clone(), Skipped::Gone));
            continue;
        };
        if collection
            .meta
            .workflow
            .as_ref()
            .is_some_and(|w| w.field.as_str() == key)
        {
            skipped.push((key.clone(), Skipped::Workflow));
        } else if field.meta.readonly {
            skipped.push((key.clone(), Skipped::ReadOnly));
        } else if !allowed(key) {
            skipped.push((key.clone(), Skipped::Forbidden));
        } else {
            payload.insert(key.clone(), value.clone());
        }
    }
    (payload, skipped)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn obj(v: Value) -> Map<String, Value> {
        v.as_object().unwrap().clone()
    }

    fn posts() -> Collection {
        serde_json::from_value(json!({"name": "posts", "fields": [
            {"name": "title", "type": "string"},
            {"name": "views", "type": "integer", "meta": {"readonly": true}},
            {"name": "secret", "type": "string"},
            {"name": "label", "type": "string", "translations": {}},
            {"name": "tags", "type": "alias", "relation": {"kind": "m2m", "collection": "tags"}}
        ]}))
        .unwrap()
    }

    #[test]
    fn delta_lists_changed_fields_only() {
        let before = obj(json!({"id": 1, "title": "a", "views": 1, "updated_at": "x"}));
        let after = obj(json!({"id": 1, "title": "b", "views": 1, "updated_at": "y"}));
        assert_eq!(
            delta(Some(&before), Some(&after)),
            obj(json!({"title": {"from": "a", "to": "b"}}))
        );
        let created = delta(None, Some(&after));
        assert_eq!(created["title"], json!({"from": null, "to": "b"}));
        assert!(!created.contains_key("id") && !created.contains_key("updated_at"));
        assert_eq!(delta(Some(&before), None)["views"], json!({"from": 1, "to": null}));
        assert!(delta(Some(&before), Some(&before)).is_empty());
    }

    #[test]
    fn visible_hides_unreadable_fields() {
        let m = obj(json!({"id": 1, "title": "a", "secret": "s"}));
        assert_eq!(visible(&m, |f| f != "secret"), obj(json!({"id": 1, "title": "a"})));
    }

    #[test]
    fn revert_writes_only_what_differs_and_is_allowed() {
        let target = obj(json!({"id": 1, "title": "old", "views": 5, "secret": "x", "gone": 1, "updated_at": "t"}));
        let current = obj(json!({"id": 1, "title": "new", "views": 9, "secret": "y"}));
        let (payload, skipped) = revert_payload(&posts(), &target, &current, |f| f != "secret");
        assert_eq!(payload, obj(json!({"title": "old"})));
        assert!(skipped.contains(&("views".into(), Skipped::ReadOnly)));
        assert!(skipped.contains(&("secret".into(), Skipped::Forbidden)));
        assert!(skipped.contains(&("gone".into(), Skipped::Gone)));
        // A locale added since the revision is cleared, not kept.
        let target = obj(json!({"label": {"ar": "أ"}}));
        let current = obj(json!({"label": {"ar": "ب", "en": "b"}}));
        let (payload, _) = revert_payload(&posts(), &target, &current, |_| true);
        assert_eq!(payload, obj(json!({"label": {"ar": "أ", "en": null}})));
        let current = obj(json!({"label": {"ar": "أ", "en": null}}));
        assert!(revert_payload(&posts(), &target, &current, |_| true).0.is_empty());
        let current = obj(json!({"id": 1, "title": "new", "views": 9, "secret": "y"}));
        // Nothing to do when the item already matches.
        let (payload, skipped) = revert_payload(&posts(), &current, &current, |_| true);
        assert!(payload.is_empty() && skipped.is_empty());
    }

    #[test]
    fn links_are_part_of_revisions_and_reverts() {
        let c: Collection = serde_json::from_value(json!({"name": "posts", "fields": [
            {"name": "title", "type": "string"},
            {"name": "tags", "type": "alias", "relation": {"kind": "m2m", "collection": "tags",
                "junction": "post_tag", "here": "post_id", "there": "tag_id"}},
            {"name": "comments", "type": "alias", "relation": {"kind": "o2m", "collection": "comments", "field": "post"}}
        ]}))
        .unwrap();
        assert_eq!(link_fields(&c), vec![("tags", "post_tag", "post_id", "tag_id")]);
        let before = obj(json!({"id": 1, "title": "a", "tags": [1, 2]}));
        let after = obj(json!({"id": 1, "title": "a", "tags": [2, 3]}));
        assert_eq!(delta(Some(&before), Some(&after)), obj(json!({"tags": {"from": [1, 2], "to": [2, 3]}})));
        let (payload, skipped) = revert_payload(&c, &before, &after, |_| true);
        assert_eq!(payload, obj(json!({"tags": [1, 2]})));
        assert!(skipped.is_empty());
        // One-to-many lists are not written back from a revision.
        let (payload, skipped) = revert_payload(&c, &obj(json!({"comments": [1]})), &obj(json!({})), |_| true);
        assert!(payload.is_empty() && skipped == vec![("comments".into(), Skipped::Gone)]);
    }
}
