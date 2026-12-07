//! Collection kinds and list helpers kept in `CollectionMeta`:
//!
//! - `singleton`: the collection holds one item (site settings, a home
//!   page). A unique index enforces it, one item per tenant in shared
//!   tenancy (see `ddl::Planner::single_index`).
//! - `sort`: an integer field the panel uses for drag-and-drop order; moving
//!   rows writes new values through ordinary updates.
//! - `archive`: a field and the value that marks an item archived; the panel
//!   hides archived items unless asked. It is a list filter, not a
//!   permission: policies still decide who reads what.

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::error::{CoreError, CoreResult};
use crate::ident::Ident;
use crate::schema::{Collection, FieldType};

/// Where archived items are marked.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Archive {
    pub field: Ident,
    /// The value an archived item has, e.g. `"archived"` or `true`.
    pub value: Value,
    /// The value restored when an item leaves the archive; `null` when the
    /// field is nullable and unset.
    #[serde(default)]
    pub unarchive: Option<Value>,
}

fn bad(m: impl Into<String>) -> CoreError {
    CoreError::InvalidConfig(m.into())
}

/// A plain column of `c` (no relation, no translation).
fn plain<'a>(c: &'a Collection, name: &str) -> CoreResult<&'a crate::schema::Field> {
    let f = c
        .find_field(name)
        .ok_or_else(|| bad(format!("`{name}` is not a field of `{}`", c.name)))?;
    if f.relation.is_some() || f.translations.is_some() || f.kind == FieldType::Alias {
        return Err(bad(format!("`{name}` must be a plain field")));
    }
    Ok(f)
}

/// Checks the kind settings of a collection.
pub fn check(c: &Collection) -> CoreResult<()> {
    if c.meta.singleton && c.is_adopted() {
        return Err(bad("an adopted table cannot be a single-item collection"));
    }
    if let Some(name) = &c.meta.sort {
        let f = plain(c, name)?;
        if !matches!(f.kind, FieldType::Integer | FieldType::BigInteger) {
            return Err(bad(format!("the sort field `{name}` must be an integer")));
        }
    }
    if let Some(a) = &c.meta.archive {
        let f = plain(c, a.field.as_str())?;
        if a.value.is_null() || !f.kind.accepts(&a.value) || matches!(f.kind, FieldType::Json | FieldType::Encrypted) {
            return Err(bad(format!("the archive value does not fit `{}`", a.field)));
        }
        match &a.unarchive {
            Some(v) if v.is_null() && !f.nullable => {
                return Err(bad(format!(
                    "`{}` is required: give a value for unarchived items",
                    a.field
                )));
            }
            Some(v) if !f.kind.accepts(v) => {
                return Err(bad(format!(
                    "the unarchive value does not fit `{}`",
                    a.field
                )));
            }
            Some(v) if *v == a.value => {
                return Err(bad("archive and unarchive values must differ"));
            }
            None if !f.nullable => {
                return Err(bad(format!(
                    "`{}` is required: give a value for unarchived items",
                    a.field
                )));
            }
            _ => {}
        }
    }
    crate::workflow::check(c)
}

/// Follows a field rename.
pub fn follow_rename(c: &mut Collection, from: &str, to: &str) {
    crate::workflow::follow_rename(c, from, to);
    if c.meta.sort.as_deref() == Some(from) {
        c.meta.sort = Some(to.to_owned());
    }
    if let Some(a) = c.meta.archive.as_mut() {
        if a.field.as_str() == from {
            if let Ok(id) = Ident::parse(to) {
                a.field = id;
            }
        }
    }
}

/// Drops settings whose field went away or no longer fits.
pub fn reconcile(c: &mut Collection) {
    crate::workflow::reconcile(c);
    let sort = c.meta.sort.take();
    let archive = c.meta.archive.take();
    c.meta.sort = sort;
    if check(c).is_err() {
        c.meta.sort = None;
    }
    c.meta.archive = archive;
    if check(c).is_err() {
        c.meta.archive = None;
    }
}

/// The filter that hides archived items, for list reads.
pub fn not_archived(a: &Archive) -> Value {
    serde_json::json!({ "_or": [
        { a.field.as_str(): { "_neq": a.value } },
        { a.field.as_str(): { "_null": true } },
    ]})
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn tasks() -> Collection {
        serde_json::from_value(json!({
            "name": "tasks",
            "fields": [
                {"name": "pos", "type": "integer", "nullable": true},
                {"name": "title", "type": "string"},
                {"name": "status", "type": "string", "default": "open"},
                {"name": "done", "type": "boolean", "nullable": true},
                {"name": "label", "type": "string", "nullable": true, "translations": {}}
            ]
        }))
        .unwrap()
    }

    fn archive(field: &str, value: Value, unarchive: Option<Value>) -> Archive {
        Archive {
            field: Ident::parse(field).unwrap(),
            value,
            unarchive,
        }
    }

    #[test]
    fn checks_sort_and_archive() {
        let mut c = tasks();
        c.meta.sort = Some("pos".into());
        c.meta.archive = Some(archive("status", json!("archived"), Some(json!("open"))));
        assert!(check(&c).is_ok());
        c.meta.archive = Some(archive("done", json!(true), None));
        assert!(check(&c).is_ok(), "nullable field may unarchive to null");
        for (sort, a) in [
            (Some("title"), None),
            (Some("label"), None),
            (Some("ghost"), None),
            (None, Some(archive("status", json!("archived"), None))),
            (None, Some(archive("status", json!(5), Some(json!("open"))))),
            (None, Some(archive("status", json!("x"), Some(json!("x"))))),
            (
                None,
                Some(archive("status", Value::Null, Some(json!("open")))),
            ),
            (None, Some(archive("label", json!("x"), None))),
        ] {
            let mut c = tasks();
            c.meta.sort = sort.map(str::to_owned);
            c.meta.archive = a;
            assert!(check(&c).is_err(), "{:?} {:?}", c.meta.sort, c.meta.archive);
        }
    }

    #[test]
    fn follows_renames_and_reconciles() {
        let mut c = tasks();
        c.meta.sort = Some("pos".into());
        c.meta.archive = Some(archive("status", json!("archived"), Some(json!("open"))));
        follow_rename(&mut c, "pos", "rank");
        follow_rename(&mut c, "status", "state");
        assert_eq!(c.meta.sort.as_deref(), Some("rank"));
        assert_eq!(c.meta.archive.as_ref().unwrap().field.as_str(), "state");
        c.fields[0].name = Ident::parse("rank").unwrap();
        reconcile(&mut c);
        assert_eq!(c.meta.sort.as_deref(), Some("rank"));
        assert!(c.meta.archive.is_none(), "state is not a field");
    }

    #[test]
    fn filter_hides_archived() {
        let f = not_archived(&archive("status", json!("archived"), Some(json!("open"))));
        assert_eq!(
            f,
            json!({"_or": [{"status": {"_neq": "archived"}}, {"status": {"_null": true}}]})
        );
    }
}
