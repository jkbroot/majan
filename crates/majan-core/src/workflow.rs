//! Editorial workflow (`meta.workflow`): a string field holds the item's
//! state, and items move between states only along listed transitions.
//!
//! - A transition may name access policies; then only callers holding one of
//!   them may take it. A transition without policies is open to anyone who may
//!   update the item. Callers with admin access (`full`) may take any listed
//!   transition, but never an unlisted one.
//! - New items start in `initial`. Only `full` callers may create an item in
//!   another state.
//! - A `locked` state freezes the item: while it is there, an update may only
//!   move it along a transition (and change the collection's sort field).
//!   `full` callers may still edit it.
//!
//! The workflow narrows what policies already allow; it never grants a write.
//! Stored values outside the listed states (rows written before the workflow
//! was set) count as `initial`.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::error::{CoreError, CoreResult};
use crate::ident::Ident;
use crate::schema::{Collection, FieldType};

/// The most states and transitions one workflow may list.
pub const MAX_STATES: usize = 20;
pub const MAX_TRANSITIONS: usize = 60;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Workflow {
    /// A plain string field of the collection.
    pub field: Ident,
    pub initial: String,
    pub states: Vec<State>,
    pub transitions: Vec<Transition>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct State {
    pub value: String,
    /// Display names by locale.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub labels: BTreeMap<String, String>,
    /// `#rrggbb`, for badges.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<String>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub locked: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Transition {
    pub from: String,
    pub to: String,
    /// Action names by locale, e.g. "Submit for review".
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub labels: BTreeMap<String, String>,
    /// Access policy ids allowed to take it; empty = anyone who may update.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub policies: Vec<String>,
}

/// Who is acting, as far as the workflow is concerned.
#[derive(Debug, Clone, Copy)]
pub struct Actor<'a> {
    /// Admin access: any listed transition, and edits of locked items.
    pub full: bool,
    /// The caller's effective access policy ids.
    pub policies: &'a [String],
}

fn bad(m: impl Into<String>) -> CoreError {
    CoreError::InvalidConfig(m.into())
}

fn valid_value(v: &str) -> bool {
    !v.is_empty()
        && v.len() <= 64
        && v.chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
}

fn valid_color(c: &str) -> bool {
    c.len() == 7 && c.starts_with('#') && c[1..].chars().all(|x| x.is_ascii_hexdigit())
}

/// Checks the workflow of `c`, if it has one.
pub fn check(c: &Collection) -> CoreResult<()> {
    let Some(w) = &c.meta.workflow else {
        return Ok(());
    };
    let f = c
        .find_field(w.field.as_str())
        .ok_or_else(|| bad(format!("`{}` is not a field of `{}`", w.field, c.name)))?;
    if f.kind != FieldType::String || f.relation.is_some() || f.translations.is_some() {
        return Err(bad(format!(
            "the workflow field `{}` must be a plain string field",
            w.field
        )));
    }
    if w.states.len() < 2 || w.states.len() > MAX_STATES {
        return Err(bad(format!("a workflow has 2 to {MAX_STATES} states")));
    }
    if w.transitions.is_empty() || w.transitions.len() > MAX_TRANSITIONS {
        return Err(bad(format!(
            "a workflow has 1 to {MAX_TRANSITIONS} transitions"
        )));
    }
    let mut seen = BTreeSet::new();
    for s in &w.states {
        if !valid_value(&s.value) {
            return Err(bad(format!(
                "state `{}`: use 1 to 64 letters, digits, `_` or `-`",
                s.value
            )));
        }
        if !seen.insert(s.value.as_str()) {
            return Err(bad(format!("state `{}` is listed twice", s.value)));
        }
        if s.color.as_deref().is_some_and(|c| !valid_color(c)) {
            return Err(bad(format!("state `{}`: colour must be #rrggbb", s.value)));
        }
        if s.labels.values().any(|l| l.chars().count() > 80) {
            return Err(bad(format!(
                "state `{}`: labels are at most 80 characters",
                s.value
            )));
        }
    }
    if !seen.contains(w.initial.as_str()) {
        return Err(bad(format!(
            "the initial state `{}` is not listed",
            w.initial
        )));
    }
    let mut pairs = BTreeSet::new();
    for t in &w.transitions {
        if !seen.contains(t.from.as_str()) || !seen.contains(t.to.as_str()) {
            return Err(bad(format!(
                "transition {} → {} names an unknown state",
                t.from, t.to
            )));
        }
        if t.from == t.to {
            return Err(bad(format!(
                "transition {} → {} goes nowhere",
                t.from, t.to
            )));
        }
        if !pairs.insert((t.from.as_str(), t.to.as_str())) {
            return Err(bad(format!(
                "transition {} → {} is listed twice",
                t.from, t.to
            )));
        }
        if t.policies.len() > 20 || t.policies.iter().any(|p| !valid_value(p)) {
            return Err(bad(format!(
                "transition {} → {}: invalid policy list",
                t.from, t.to
            )));
        }
        if t.labels.values().any(|l| l.chars().count() > 80) {
            return Err(bad(format!(
                "transition {} → {}: labels are at most 80 characters",
                t.from, t.to
            )));
        }
    }
    if let Some(d) = &f.default {
        if d.as_str() != Some(w.initial.as_str()) {
            return Err(bad(format!(
                "the default of `{}` must be the initial state or none",
                w.field
            )));
        }
    }
    Ok(())
}

/// Follows a field rename.
pub fn follow_rename(c: &mut Collection, from: &str, to: &str) {
    if let Some(w) = c.meta.workflow.as_mut() {
        if w.field.as_str() == from {
            if let Ok(id) = Ident::parse(to) {
                w.field = id;
            }
        }
    }
}

/// Drops the workflow when its field went away or no longer fits.
pub fn reconcile(c: &mut Collection) {
    if check(c).is_err() {
        c.meta.workflow = None;
    }
}

impl Workflow {
    /// The state a stored value stands for.
    pub fn state_of<'a>(&'a self, stored: Option<&Value>) -> &'a State {
        let v = stored.and_then(Value::as_str);
        self.states
            .iter()
            .find(|s| Some(s.value.as_str()) == v)
            .or_else(|| self.states.iter().find(|s| s.value == self.initial))
            .expect("checked: the initial state is listed")
    }

    fn may_take(t: &Transition, actor: Actor<'_>) -> bool {
        actor.full || t.policies.is_empty() || t.policies.iter().any(|p| actor.policies.contains(p))
    }

    /// The transitions `actor` may take from the stored value.
    pub fn available<'a>(
        &'a self,
        stored: Option<&Value>,
        actor: Actor<'_>,
    ) -> Vec<&'a Transition> {
        let from = &self.state_of(stored).value;
        self.transitions
            .iter()
            .filter(|t| &t.from == from && Self::may_take(t, actor))
            .collect()
    }

    /// Prepares a create: an item without a state starts in `initial`;
    /// only `full` callers may name another state.
    pub fn on_create(&self, payload: &mut Map<String, Value>, actor: Actor<'_>) -> CoreResult<()> {
        let field = self.field.as_str();
        match payload.get(field) {
            None | Some(Value::Null) => {
                payload.insert(field.to_owned(), Value::String(self.initial.clone()));
                Ok(())
            }
            Some(v) if v.as_str() == Some(self.initial.as_str()) => Ok(()),
            Some(v)
                if actor.full
                    && self
                        .states
                        .iter()
                        .any(|s| Some(s.value.as_str()) == v.as_str()) =>
            {
                Ok(())
            }
            Some(_) => Err(CoreError::InvalidValue {
                field: field.to_owned(),
                reason: format!("new items start in `{}`", self.initial),
            }),
        }
    }

    /// Checks an update of an item whose stored row is `stored`. Returns
    /// `true` when the change moves the item to another state; the caller
    /// then guards the write on the stored value, so two concurrent moves
    /// cannot both succeed. `sort` is the collection's sort field, which a
    /// locked item may still change.
    pub fn on_update(
        &self,
        stored: &Map<String, Value>,
        change: &Map<String, Value>,
        actor: Actor<'_>,
        sort: Option<&str>,
    ) -> CoreResult<bool> {
        let field = self.field.as_str();
        let state = self.state_of(stored.get(field));
        let target = change
            .get(field)
            .filter(|v| v.as_str() != Some(state.value.as_str()));
        let moves = match target {
            None => false,
            Some(v) => {
                let to = v.as_str().ok_or_else(|| CoreError::InvalidValue {
                    field: field.to_owned(),
                    reason: "a state is required".into(),
                })?;
                let t = self
                    .transitions
                    .iter()
                    .find(|t| t.from == state.value && t.to == to)
                    .ok_or_else(|| CoreError::InvalidValue {
                        field: field.to_owned(),
                        reason: "this state change is not allowed".into(),
                    })?;
                if !Self::may_take(t, actor) {
                    return Err(CoreError::Forbidden);
                }
                true
            }
        };
        if state.locked && !actor.full {
            let edits_other = change
                .iter()
                .any(|(k, v)| k != field && Some(k.as_str()) != sort && stored.get(k) != Some(v));
            if edits_other {
                return Err(CoreError::InvalidValue {
                    field: field.to_owned(),
                    reason: "the item is locked in its current state".into(),
                });
            }
        }
        Ok(moves)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn posts(workflow: Value) -> Collection {
        serde_json::from_value(json!({
            "name": "posts",
            "fields": [
                {"name": "title", "type": "string"},
                {"name": "status", "type": "string", "nullable": true},
                {"name": "pos", "type": "integer", "nullable": true},
                {"name": "views", "type": "integer", "nullable": true},
                {"name": "label", "type": "string", "nullable": true, "translations": {}}
            ],
            "meta": {"workflow": workflow}
        }))
        .unwrap()
    }

    fn editorial() -> Value {
        json!({
            "field": "status",
            "initial": "draft",
            "states": [
                {"value": "draft", "labels": {"en": "Draft"}},
                {"value": "review", "color": "#f59e0b"},
                {"value": "published", "locked": true}
            ],
            "transitions": [
                {"from": "draft", "to": "review"},
                {"from": "review", "to": "draft", "policies": ["reviewers"]},
                {"from": "review", "to": "published", "policies": ["reviewers"]},
                {"from": "published", "to": "draft", "policies": ["chiefs"]}
            ]
        })
    }

    fn row(v: Value) -> Map<String, Value> {
        v.as_object().unwrap().clone()
    }

    const NONE: &[String] = &[];

    fn as_(p: &[String]) -> Actor<'_> {
        Actor {
            full: false,
            policies: p,
        }
    }

    #[test]
    fn checks_definitions() {
        assert!(check(&posts(editorial())).is_ok());
        let bad_ones = [
            json!({"field": "title2", "initial": "a", "states": [{"value": "a"}, {"value": "b"}], "transitions": [{"from": "a", "to": "b"}]}),
            json!({"field": "pos", "initial": "a", "states": [{"value": "a"}, {"value": "b"}], "transitions": [{"from": "a", "to": "b"}]}),
            json!({"field": "label", "initial": "a", "states": [{"value": "a"}, {"value": "b"}], "transitions": [{"from": "a", "to": "b"}]}),
            json!({"field": "status", "initial": "a", "states": [{"value": "a"}], "transitions": [{"from": "a", "to": "a"}]}),
            json!({"field": "status", "initial": "c", "states": [{"value": "a"}, {"value": "b"}], "transitions": [{"from": "a", "to": "b"}]}),
            json!({"field": "status", "initial": "a", "states": [{"value": "a"}, {"value": "a"}], "transitions": [{"from": "a", "to": "b"}]}),
            json!({"field": "status", "initial": "a", "states": [{"value": "a"}, {"value": "b c"}], "transitions": [{"from": "a", "to": "b c"}]}),
            json!({"field": "status", "initial": "a", "states": [{"value": "a"}, {"value": "b"}], "transitions": []}),
            json!({"field": "status", "initial": "a", "states": [{"value": "a"}, {"value": "b"}], "transitions": [{"from": "a", "to": "x"}]}),
            json!({"field": "status", "initial": "a", "states": [{"value": "a"}, {"value": "b"}], "transitions": [{"from": "a", "to": "a"}]}),
            json!({"field": "status", "initial": "a", "states": [{"value": "a"}, {"value": "b"}], "transitions": [{"from": "a", "to": "b"}, {"from": "a", "to": "b"}]}),
            json!({"field": "status", "initial": "a", "states": [{"value": "a"}, {"value": "b", "color": "red"}], "transitions": [{"from": "a", "to": "b"}]}),
            json!({"field": "status", "initial": "a", "states": [{"value": "a"}, {"value": "b"}], "transitions": [{"from": "a", "to": "b", "policies": ["x'y"]}]}),
        ];
        for w in bad_ones {
            assert!(check(&posts(w.clone())).is_err(), "{w}");
        }
        let mut c = posts(editorial());
        c.fields[1].default = Some(json!("review"));
        assert!(check(&c).is_err(), "default must be the initial state");
        c.fields[1].default = Some(json!("draft"));
        assert!(check(&c).is_ok());
        assert!(
            serde_json::from_value::<Workflow>(json!({"field": "status", "initial": "a", "states": [], "transitions": [], "extra": 1}))
                .is_err()
        );
    }

    #[test]
    fn creates_start_in_initial() {
        let w: Workflow = serde_json::from_value(editorial()).unwrap();
        let mut p = row(json!({"title": "x"}));
        w.on_create(&mut p, as_(NONE)).unwrap();
        assert_eq!(p["status"], "draft");
        let mut p = row(json!({"status": null}));
        w.on_create(&mut p, as_(NONE)).unwrap();
        assert_eq!(p["status"], "draft");
        assert!(
            w.on_create(&mut row(json!({"status": "published"})), as_(NONE))
                .is_err()
        );
        let full = Actor {
            full: true,
            policies: NONE,
        };
        assert!(
            w.on_create(&mut row(json!({"status": "published"})), full)
                .is_ok()
        );
        assert!(
            w.on_create(&mut row(json!({"status": "ghost"})), full)
                .is_err()
        );
        assert!(w.on_create(&mut row(json!({"status": 3})), full).is_err());
    }

    #[test]
    fn transitions_follow_the_graph_and_policies() {
        let w: Workflow = serde_json::from_value(editorial()).unwrap();
        let reviewers = vec!["reviewers".to_owned()];
        let draft = row(json!({"title": "a", "status": "draft"}));
        let review = row(json!({"title": "a", "status": "review"}));
        // Open transition.
        assert_eq!(
            w.on_update(&draft, &row(json!({"status": "review"})), as_(NONE), None),
            Ok(true)
        );
        // Not listed, whoever asks.
        let skip = row(json!({"status": "published"}));
        assert!(matches!(
            w.on_update(&draft, &skip, as_(&reviewers), None),
            Err(CoreError::InvalidValue { .. })
        ));
        assert!(
            w.on_update(
                &draft,
                &skip,
                Actor {
                    full: true,
                    policies: NONE
                },
                None
            )
            .is_err()
        );
        // Policy-bound.
        assert_eq!(
            w.on_update(&review, &skip, as_(NONE), None),
            Err(CoreError::Forbidden)
        );
        assert_eq!(w.on_update(&review, &skip, as_(&reviewers), None), Ok(true));
        assert_eq!(
            w.on_update(
                &review,
                &skip,
                Actor {
                    full: true,
                    policies: NONE
                },
                None
            ),
            Ok(true)
        );
        // Same state, or no state in the change: no move.
        assert_eq!(
            w.on_update(
                &review,
                &row(json!({"status": "review", "title": "b"})),
                as_(NONE),
                None
            ),
            Ok(false)
        );
        assert_eq!(
            w.on_update(&review, &row(json!({"title": "b"})), as_(NONE), None),
            Ok(false)
        );
        // Null is not a state.
        assert!(
            w.on_update(
                &review,
                &row(json!({"status": null})),
                as_(&reviewers),
                None
            )
            .is_err()
        );
        // Unknown stored values count as the initial state.
        let legacy = row(json!({"status": null}));
        assert_eq!(
            w.on_update(&legacy, &row(json!({"status": "review"})), as_(NONE), None),
            Ok(true)
        );
        assert_eq!(w.available(Some(&json!("odd")), as_(NONE)).len(), 1);
        assert_eq!(w.available(Some(&json!("review")), as_(NONE)).len(), 0);
        assert_eq!(
            w.available(Some(&json!("review")), as_(&reviewers)).len(),
            2
        );
    }

    #[test]
    fn locked_states_freeze_content() {
        let w: Workflow = serde_json::from_value(editorial()).unwrap();
        let published = row(json!({"title": "a", "status": "published", "pos": 1}));
        let chiefs = vec!["chiefs".to_owned()];
        assert!(
            w.on_update(&published, &row(json!({"title": "b"})), as_(&chiefs), None)
                .is_err()
        );
        assert!(
            w.on_update(&published, &row(json!({"title": "a"})), as_(NONE), None)
                .is_ok(),
            "unchanged values pass"
        );
        assert!(
            w.on_update(&published, &row(json!({"pos": 4})), as_(NONE), Some("pos"))
                .is_ok(),
            "sort field"
        );
        assert!(
            w.on_update(&published, &row(json!({"pos": 4})), as_(NONE), None)
                .is_err()
        );
        assert_eq!(
            w.on_update(
                &published,
                &row(json!({"status": "draft"})),
                as_(&chiefs),
                None
            ),
            Ok(true)
        );
        assert!(
            w.on_update(
                &published,
                &row(json!({"status": "draft", "title": "b"})),
                as_(&chiefs),
                None
            )
            .is_err(),
            "leave first, then edit"
        );
        assert!(
            w.on_update(
                &published,
                &row(json!({"title": "b"})),
                Actor {
                    full: true,
                    policies: NONE
                },
                None
            )
            .is_ok()
        );
    }

    #[test]
    fn follows_renames_and_reconciles() {
        let mut c = posts(editorial());
        follow_rename(&mut c, "status", "state");
        assert_eq!(c.meta.workflow.as_ref().unwrap().field.as_str(), "state");
        reconcile(&mut c);
        assert!(c.meta.workflow.is_none(), "state is not a field");
    }
}
