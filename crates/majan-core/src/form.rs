//! How the panel lays out an item's form: field groups and conditions.
//!
//! - A collection lists its groups (`meta.groups`): a titled section, an
//!   accordion that opens and closes, or a tab. Consecutive tabs show as
//!   one tab bar. A field joins a group with `meta.group`.
//! - A field's `meta.conditions` hide it, make it read-only or required
//!   while another field of the same item has a given value.
//!
//! Conditions shape the form; what a caller may read or write is still
//! decided by policies. The server enforces one effect itself: a field
//! made required by a condition must have a value when the item is
//! created or saved ([`required_missing`], column fields only).
//!
//! [`check`] refuses unknown groups, conditions on unknown fields and
//! badly shaped conditions; [`reconcile`] and [`follow_rename`] keep a
//! collection right after its fields or groups change.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::error::{CoreError, CoreResult};
use crate::ident::Ident;
use crate::schema::Collection;

/// Most groups one collection may have.
pub const MAX_GROUPS: usize = 30;
/// Most conditions one field may have.
pub const MAX_CONDITIONS: usize = 10;
const MAX_LABEL: usize = 100;

/// A test on another field's current value.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Condition {
    pub field: String,
    pub op: ConditionOp,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub value: Option<Value>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ConditionOp {
    Eq,
    Neq,
    In,
    NotIn,
    Empty,
    NotEmpty,
}

impl Condition {
    /// Whether the value fits the operator: `eq`/`neq` take a value,
    /// `in`/`not_in` a list, `empty`/`not_empty` none.
    pub fn shape(&self) -> Result<(), &'static str> {
        let needs_value = matches!(
            self.op,
            ConditionOp::Eq | ConditionOp::Neq | ConditionOp::In | ConditionOp::NotIn
        );
        let list = matches!(self.op, ConditionOp::In | ConditionOp::NotIn);
        match &self.value {
            None if needs_value => Err("needs a value"),
            Some(v) if list && !v.as_array().is_some_and(|a| a.len() <= 100) => {
                Err("needs a list of at most 100 values")
            }
            Some(_) if !needs_value => Err("takes no value"),
            _ => Ok(()),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GroupKind {
    #[default]
    Section,
    Accordion,
    Tab,
}

/// A group of fields in the item form.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FieldGroup {
    pub key: String,
    #[serde(default)]
    pub kind: GroupKind,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub labels: BTreeMap<String, String>,
    /// Accordions only: open when the form opens.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub open: bool,
}

/// What a field becomes while its condition holds.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FieldCondition {
    pub when: Condition,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub hidden: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub readonly: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub required: bool,
}

fn bad(m: String) -> CoreError {
    CoreError::InvalidConfig(m)
}

fn labels_ok(l: &BTreeMap<String, String>) -> bool {
    l.len() <= 20
        && l.iter().all(|(k, v)| {
            (1..=10).contains(&k.len())
                && k.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
                && v.chars().count() <= MAX_LABEL
        })
}

/// Checks the collection's groups and every field's group and conditions.
pub fn check(c: &Collection) -> CoreResult<()> {
    crate::sealed::check(c)?;
    let groups = &c.meta.groups;
    if groups.len() > MAX_GROUPS {
        return Err(bad(format!("at most {MAX_GROUPS} field groups")));
    }
    let mut keys = BTreeSet::new();
    for g in groups {
        Ident::parse(&g.key).map_err(|e| bad(format!("group `{}`: {e}", g.key)))?;
        if c.find_field(&g.key).is_some() {
            return Err(bad(format!("group `{}` has the name of a field", g.key)));
        }
        if !keys.insert(g.key.as_str()) {
            return Err(bad(format!("group `{}` appears twice", g.key)));
        }
        if !labels_ok(&g.labels) {
            return Err(bad(format!(
                "group `{}`: labels are short locale codes and at most {MAX_LABEL} characters",
                g.key
            )));
        }
        if g.open && g.kind != GroupKind::Accordion {
            return Err(bad(format!(
                "group `{}`: only accordions open and close",
                g.key
            )));
        }
    }
    for f in &c.fields {
        if let Some(g) = &f.meta.group {
            if !keys.contains(g.as_str()) {
                return Err(bad(format!(
                    "`{}` is in group `{g}`, which does not exist",
                    f.name
                )));
            }
        }
        if f.meta.conditions.len() > MAX_CONDITIONS {
            return Err(bad(format!(
                "`{}`: at most {MAX_CONDITIONS} conditions",
                f.name
            )));
        }
        for fc in &f.meta.conditions {
            let w = &fc.when;
            if w.field == f.name.as_str() || c.find_field(&w.field).is_none() {
                return Err(bad(format!(
                    "`{}` depends on `{}`, which is not another field of `{}`",
                    f.name, w.field, c.name
                )));
            }
            w.shape()
                .map_err(|m| bad(format!("the condition on `{}` {m}", f.name)))?;
            if !(fc.hidden || fc.readonly || fc.required) {
                return Err(bad(format!(
                    "a condition on `{}` hides it, makes it read-only or required",
                    f.name
                )));
            }
        }
    }
    Ok(())
}

/// Drops group memberships and conditions that point at what is gone.
pub fn reconcile(c: &mut Collection) {
    let keys: BTreeSet<String> = c.meta.groups.iter().map(|g| g.key.clone()).collect();
    let names: BTreeSet<String> = c.fields.iter().map(|f| f.name.to_string()).collect();
    for f in &mut c.fields {
        if f.meta.group.as_ref().is_some_and(|g| !keys.contains(g)) {
            f.meta.group = None;
        }
        f.meta
            .conditions
            .retain(|fc| names.contains(&fc.when.field));
    }
}

/// Conditions follow a renamed field.
pub fn follow_rename(c: &mut Collection, from: &str, to: &str) {
    for f in &mut c.fields {
        for fc in &mut f.meta.conditions {
            if fc.when.field == from {
                fc.when.field = to.to_owned();
            }
        }
    }
}

/// Whether a condition holds for an item's values (relations by id).
pub fn holds(w: &Condition, values: &serde_json::Map<String, Value>) -> bool {
    let v = match values.get(&w.field) {
        Some(Value::Object(o)) if o.contains_key("id") => {
            o.get("id").cloned().unwrap_or(Value::Null)
        }
        Some(v) => v.clone(),
        None => Value::Null,
    };
    let empty = match &v {
        Value::Null => true,
        Value::String(s) => s.is_empty(),
        Value::Array(a) => a.is_empty(),
        _ => false,
    };
    let same = |a: &Value, b: &Value| a == b || (scalar(a).is_some() && scalar(a) == scalar(b));
    let any = || {
        w.value
            .as_ref()
            .and_then(Value::as_array)
            .is_some_and(|l| l.iter().any(|x| same(&v, x)))
    };
    match w.op {
        ConditionOp::Empty => empty,
        ConditionOp::NotEmpty => !empty,
        ConditionOp::Eq => w.value.as_ref().is_some_and(|x| same(&v, x)),
        ConditionOp::Neq => !w.value.as_ref().is_some_and(|x| same(&v, x)),
        ConditionOp::In => any(),
        ConditionOp::NotIn => !any(),
    }
}

/// The first column field a condition makes required that has no value
/// in `values` (the payload on create, the stored row with the changes on
/// update). Many-to-many and one-to-many fields are left to the panel.
pub fn required_missing<'a>(
    c: &'a Collection,
    values: &serde_json::Map<String, Value>,
) -> Option<&'a str> {
    c.fields.iter().filter(|f| !f.is_alias()).find_map(|f| {
        let required = f
            .meta
            .conditions
            .iter()
            .any(|fc| fc.required && holds(&fc.when, values));
        let empty = match values.get(f.name.as_str()) {
            None | Some(Value::Null) => true,
            Some(Value::String(s)) => s.trim().is_empty(),
            Some(Value::Array(a)) => a.is_empty(),
            Some(Value::Object(o)) => o.values().all(Value::is_null),
            _ => false,
        };
        (required && empty).then_some(f.name.as_str())
    })
}

/// A scalar as text, so `2` and `"2"` compare equal (form inputs send text).
fn scalar(v: &Value) -> Option<String> {
    match v {
        Value::String(s) => Some(s.clone()),
        Value::Number(n) => Some(n.to_string()),
        Value::Bool(b) => Some(b.to_string()),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn coll(v: Value) -> Collection {
        serde_json::from_value(v).unwrap()
    }

    fn base(groups: Value, fields: Value) -> Value {
        json!({"name": "orders", "meta": {"groups": groups}, "fields": fields})
    }

    #[test]
    fn groups_and_conditions_are_checked() {
        let ok = coll(base(
            json!([{"key": "main", "labels": {"ar": "الأساس"}}, {"key": "ship", "kind": "accordion", "open": true}, {"key": "extra", "kind": "tab"}]),
            json!([
                {"name": "status", "type": "string", "meta": {"group": "main"}},
                {"name": "address", "type": "text", "meta": {"group": "ship", "conditions": [
                    {"when": {"field": "status", "op": "in", "value": ["paid", "sent"]}, "required": true},
                    {"when": {"field": "status", "op": "empty"}, "hidden": true}
                ]}},
                {"name": "note", "type": "text"}
            ]),
        ));
        check(&ok).unwrap();
        let round: Collection = serde_json::from_value(serde_json::to_value(&ok).unwrap()).unwrap();
        assert_eq!(round, ok, "round trip");

        let field = |meta: Value| {
            base(
                json!([{"key": "main"}]),
                json!([{"name": "status", "type": "string"}, {"name": "x", "type": "string", "meta": meta}]),
            )
        };
        for (what, v) in [
            ("unknown group", field(json!({"group": "ghost"}))),
            (
                "unknown field",
                field(
                    json!({"conditions": [{"when": {"field": "ghost", "op": "empty"}, "hidden": true}]}),
                ),
            ),
            (
                "itself",
                field(
                    json!({"conditions": [{"when": {"field": "x", "op": "empty"}, "hidden": true}]}),
                ),
            ),
            (
                "no value",
                field(
                    json!({"conditions": [{"when": {"field": "status", "op": "eq"}, "hidden": true}]}),
                ),
            ),
            (
                "not a list",
                field(
                    json!({"conditions": [{"when": {"field": "status", "op": "in", "value": "a"}, "hidden": true}]}),
                ),
            ),
            (
                "stray value",
                field(
                    json!({"conditions": [{"when": {"field": "status", "op": "empty", "value": 1}, "hidden": true}]}),
                ),
            ),
            (
                "no effect",
                field(json!({"conditions": [{"when": {"field": "status", "op": "empty"}}]})),
            ),
            (
                "duplicate group",
                base(json!([{"key": "a"}, {"key": "a"}]), json!([])),
            ),
            (
                "group named like a field",
                base(
                    json!([{"key": "status"}]),
                    json!([{"name": "status", "type": "string"}]),
                ),
            ),
            ("bad key", base(json!([{"key": "a b"}]), json!([]))),
            (
                "open section",
                base(json!([{"key": "a", "open": true}]), json!([])),
            ),
            (
                "long label",
                base(
                    json!([{"key": "a", "labels": {"ar": "x".repeat(101)}}]),
                    json!([]),
                ),
            ),
        ] {
            assert!(check(&coll(v)).is_err(), "{what}");
        }
        assert!(serde_json::from_value::<Collection>(field(json!({"conditions": [{"when": {"field": "status", "op": "empty"}, "hidden": true, "script": "x"}]}))).is_err(), "unknown key");
    }

    #[test]
    fn reconcile_and_rename() {
        let mut c = coll(base(
            json!([{"key": "main"}]),
            json!([
                {"name": "status", "type": "string"},
                {"name": "x", "type": "string", "meta": {"group": "main", "conditions": [{"when": {"field": "status", "op": "not_empty"}, "readonly": true}]}}
            ]),
        ));
        follow_rename(&mut c, "status", "stage");
        assert_eq!(c.fields[1].meta.conditions[0].when.field, "stage");
        c.meta.groups.clear();
        c.fields.retain(|f| f.name.as_str() != "status");
        reconcile(&mut c);
        assert_eq!(c.fields[0].meta.group, None);
        assert!(c.fields[0].meta.conditions.is_empty());
        check(&c).unwrap();
    }

    #[test]
    fn conditions_hold() {
        let vals =
            json!({"status": "paid", "qty": 2, "tags": [], "author": {"id": 7, "name": "x"}});
        let v = vals.as_object().unwrap();
        let w = |field: &str, op: ConditionOp, value: Option<Value>| Condition {
            field: field.into(),
            op,
            value,
        };
        assert!(holds(&w("status", ConditionOp::Eq, Some(json!("paid"))), v));
        assert!(
            holds(&w("qty", ConditionOp::Eq, Some(json!("2"))), v),
            "text and number"
        );
        assert!(holds(
            &w("status", ConditionOp::In, Some(json!(["sent", "paid"]))),
            v
        ));
        assert!(holds(
            &w("status", ConditionOp::NotIn, Some(json!(["sent"]))),
            v
        ));
        assert!(holds(&w("tags", ConditionOp::Empty, None), v));
        assert!(holds(&w("missing", ConditionOp::Empty, None), v));
        assert!(
            holds(&w("author", ConditionOp::Eq, Some(json!(7))), v),
            "relation by id"
        );
        assert!(!holds(
            &w("status", ConditionOp::Neq, Some(json!("paid"))),
            v
        ));

        let c = coll(base(
            json!([]),
            json!([
                {"name": "status", "type": "string"},
                {"name": "address", "type": "text", "meta": {"conditions": [{"when": {"field": "status", "op": "eq", "value": "sent"}, "required": true}]}},
                {"name": "tags", "type": "alias", "relation": {"kind": "m2m", "collection": "tags"}, "meta": {"conditions": [{"when": {"field": "status", "op": "eq", "value": "sent"}, "required": true}]}}
            ]),
        ));
        let m = |v: Value| v.as_object().unwrap().clone();
        assert_eq!(
            required_missing(&c, &m(json!({"status": "sent"}))),
            Some("address")
        );
        assert_eq!(
            required_missing(&c, &m(json!({"status": "sent", "address": "  "}))),
            Some("address")
        );
        assert_eq!(
            required_missing(&c, &m(json!({"status": "sent", "address": "x"}))),
            None,
            "m2m left to the panel"
        );
        assert_eq!(required_missing(&c, &m(json!({"status": "draft"}))), None);
    }
}
