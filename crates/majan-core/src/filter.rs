//! The JSON filter language shared by the REST API, permissions and dashboards.
//!
//! ```json
//! { "_and": [ { "status": { "_eq": "published" } }, { "price": { "_gt": 10 } } ] }
//! ```
//!
//! Permission rules may use variables that are resolved per request:
//! `$CURRENT_USER`, `$CURRENT_ROLE`, `$CURRENT_TENANT`, `$NOW`.

use serde_json::{Map, Value};

use crate::error::{CoreError, CoreResult};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Op {
    Eq,
    Neq,
    Lt,
    Lte,
    Gt,
    Gte,
    In,
    Nin,
    Null,
    NotNull,
    Contains,
    StartsWith,
    /// `{lat, lng, km}` on a `geo_point` field (`crate::geo`).
    WithinRadius,
    /// `{south, west, north, east}` on a `geo_point` field.
    WithinBox,
}

impl Op {
    fn parse(s: &str) -> CoreResult<Self> {
        Ok(match s {
            "_eq" => Op::Eq,
            "_neq" => Op::Neq,
            "_lt" => Op::Lt,
            "_lte" => Op::Lte,
            "_gt" => Op::Gt,
            "_gte" => Op::Gte,
            "_in" => Op::In,
            "_nin" => Op::Nin,
            "_null" => Op::Null,
            "_nnull" => Op::NotNull,
            "_contains" => Op::Contains,
            "_starts_with" => Op::StartsWith,
            "_within_radius" => Op::WithinRadius,
            "_within_box" => Op::WithinBox,
            other => {
                return Err(CoreError::InvalidFilter(format!(
                    "unknown operator `{other}`"
                )));
            }
        })
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum Filter {
    And(Vec<Filter>),
    Or(Vec<Filter>),
    Cond {
        field: String,
        op: Op,
        value: Value,
    },
    /// A condition on related rows: `{"author": {"name": {"_eq": "x"}}}` or
    /// `{"comments": {"_some": {...}}}` / `{"_none": {...}}` for to-many relations.
    Rel {
        field: String,
        quant: Quant,
        filter: Box<Filter>,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Quant {
    Some,
    None,
}

/// Guards against pathological nesting sent by clients.
const MAX_DEPTH: usize = 8;
const MAX_IN_ITEMS: usize = 500;

impl Filter {
    pub fn parse(value: &Value) -> CoreResult<Self> {
        Self::parse_at(value, 0)
    }

    fn parse_at(value: &Value, depth: usize) -> CoreResult<Self> {
        if depth > MAX_DEPTH {
            return Err(CoreError::InvalidFilter("nested too deeply".into()));
        }
        let obj = value
            .as_object()
            .ok_or_else(|| CoreError::InvalidFilter("a filter must be an object".into()))?;

        let mut parts = Vec::new();
        for (key, inner) in obj {
            match key.as_str() {
                "_and" | "_or" => {
                    let items = inner.as_array().ok_or_else(|| {
                        CoreError::InvalidFilter(format!("`{key}` expects an array"))
                    })?;
                    let children = items
                        .iter()
                        .map(|v| Self::parse_at(v, depth + 1))
                        .collect::<CoreResult<Vec<_>>>()?;
                    parts.push(if key == "_and" {
                        Filter::And(children)
                    } else {
                        Filter::Or(children)
                    });
                }
                field => parts.extend(Self::parse_field(field, inner, depth)?),
            }
        }
        Ok(if parts.len() == 1 {
            parts.pop().unwrap()
        } else {
            Filter::And(parts)
        })
    }

    fn parse_field(field: &str, ops: &Value, depth: usize) -> CoreResult<Vec<Filter>> {
        let ops: &Map<String, Value> = ops.as_object().ok_or_else(|| {
            CoreError::InvalidFilter(format!("`{field}` expects an operator object"))
        })?;
        // Relational: keys are field names (no leading `_`) or `_some` / `_none`.
        let quant = match ops.keys().next().map(String::as_str) {
            Some("_some") if ops.len() == 1 => Some(Quant::Some),
            Some("_none") if ops.len() == 1 => Some(Quant::None),
            _ if !ops.is_empty() && ops.keys().all(|k| !k.starts_with('_')) => {
                let inner = Self::parse_at(&Value::Object(ops.clone()), depth + 1)?;
                return Ok(vec![Filter::Rel {
                    field: field.to_owned(),
                    quant: Quant::Some,
                    filter: Box::new(inner),
                }]);
            }
            _ => None,
        };
        if let Some(quant) = quant {
            let inner = Self::parse_at(ops.values().next().unwrap(), depth + 1)?;
            return Ok(vec![Filter::Rel {
                field: field.to_owned(),
                quant,
                filter: Box::new(inner),
            }]);
        }
        ops.iter()
            .map(|(op, value)| {
                let op = Op::parse(op)?;
                match op {
                    Op::WithinRadius => {
                        crate::geo::Circle::parse(value, field)?;
                    }
                    Op::WithinBox => {
                        crate::geo::Bbox::parse(value, field)?;
                    }
                    _ => {}
                }
                if matches!(op, Op::In | Op::Nin) {
                    let arr = value.as_array().ok_or_else(|| {
                        CoreError::InvalidFilter(format!("`{field}` _in/_nin expects an array"))
                    })?;
                    if arr.len() > MAX_IN_ITEMS {
                        return Err(CoreError::LimitExceeded(format!(
                            "_in accepts at most {MAX_IN_ITEMS} items"
                        )));
                    }
                }
                Ok(Filter::Cond {
                    field: field.to_owned(),
                    op,
                    value: value.clone(),
                })
            })
            .collect()
    }

    /// Replaces `$CURRENT_USER`-style variables with real values.
    pub fn resolve(self, vars: &Variables) -> Filter {
        match self {
            Filter::And(v) => Filter::And(v.into_iter().map(|f| f.resolve(vars)).collect()),
            Filter::Or(v) => Filter::Or(v.into_iter().map(|f| f.resolve(vars)).collect()),
            Filter::Cond { field, op, value } => Filter::Cond {
                field,
                op,
                value: vars.substitute(value),
            },
            Filter::Rel {
                field,
                quant,
                filter,
            } => Filter::Rel {
                field,
                quant,
                filter: Box::new(filter.resolve(vars)),
            },
        }
    }

    pub fn and(self, other: Filter) -> Filter {
        match self {
            Filter::And(mut v) => {
                v.push(other);
                Filter::And(v)
            }
            f => Filter::And(vec![f, other]),
        }
    }
}

/// Per-request values available to permission rules.
#[derive(Debug, Clone, Default)]
pub struct Variables {
    pub current_user: Option<i64>,
    pub current_role: Option<String>,
    pub current_tenant: Option<i64>,
    pub now: Option<String>,
}

impl Variables {
    fn substitute(&self, value: Value) -> Value {
        match value {
            Value::String(s) => match s.as_str() {
                "$CURRENT_USER" => self.current_user.map_or(Value::Null, Value::from),
                "$CURRENT_ROLE" => self.current_role.clone().map_or(Value::Null, Value::from),
                "$CURRENT_TENANT" => self.current_tenant.map_or(Value::Null, Value::from),
                "$NOW" => self.now.clone().map_or(Value::Null, Value::from),
                _ => Value::String(s),
            },
            Value::Array(a) => Value::Array(a.into_iter().map(|v| self.substitute(v)).collect()),
            other => other,
        }
    }
}

/// Evaluates a filter against a JSON document in memory (flow conditions).
/// Relational filters descend into nested objects; on arrays `_some` / `_none`
/// test the elements.
pub fn matches(filter: &Filter, doc: &Value) -> bool {
    match filter {
        Filter::And(v) => v.iter().all(|f| matches(f, doc)),
        Filter::Or(v) => v.iter().any(|f| matches(f, doc)),
        Filter::Rel {
            field,
            quant,
            filter,
        } => {
            let inner = doc.get(field.as_str()).unwrap_or(&Value::Null);
            let any = match inner {
                Value::Array(items) => items.iter().any(|i| matches(filter, i)),
                other => matches(filter, other),
            };
            match quant {
                Quant::Some => any,
                Quant::None => !any,
            }
        }
        Filter::Cond { field, op, value } => {
            let actual = doc.get(field.as_str()).unwrap_or(&Value::Null);
            compare(actual, *op, value)
        }
    }
}

fn as_f64(v: &Value) -> Option<f64> {
    match v {
        Value::Number(n) => n.as_f64(),
        Value::String(s) => s.parse().ok(),
        _ => None,
    }
}

fn loose_eq(a: &Value, b: &Value) -> bool {
    a == b || matches!((as_f64(a), as_f64(b)), (Some(x), Some(y)) if x == y)
}

fn order(a: &Value, b: &Value) -> Option<std::cmp::Ordering> {
    match (as_f64(a), as_f64(b)) {
        (Some(x), Some(y)) => x.partial_cmp(&y),
        _ => match (a.as_str(), b.as_str()) {
            (Some(x), Some(y)) => Some(x.cmp(y)),
            _ => None,
        },
    }
}

fn compare(actual: &Value, op: Op, expected: &Value) -> bool {
    use std::cmp::Ordering::*;
    match op {
        Op::Eq => loose_eq(actual, expected),
        Op::Neq => !loose_eq(actual, expected),
        Op::Lt => order(actual, expected) == Some(Less),
        Op::Lte => matches!(order(actual, expected), Some(Less | Equal)),
        Op::Gt => order(actual, expected) == Some(Greater),
        Op::Gte => matches!(order(actual, expected), Some(Greater | Equal)),
        Op::In => expected
            .as_array()
            .is_some_and(|a| a.iter().any(|e| loose_eq(actual, e))),
        Op::Nin => !expected
            .as_array()
            .is_some_and(|a| a.iter().any(|e| loose_eq(actual, e))),
        Op::Null => actual.is_null(),
        Op::NotNull => !actual.is_null(),
        Op::Contains => match (actual, expected.as_str()) {
            (Value::String(s), Some(e)) => s.to_lowercase().contains(&e.to_lowercase()),
            (Value::Array(a), _) => a.iter().any(|x| loose_eq(x, expected)),
            _ => false,
        },
        Op::StartsWith => {
            matches!((actual.as_str(), expected.as_str()), (Some(s), Some(e)) if s.to_lowercase().starts_with(&e.to_lowercase()))
        }
        Op::WithinRadius => {
            crate::geo::Circle::parse(expected, "").is_ok_and(|c| crate::geo::within_radius(actual, &c))
        }
        Op::WithinBox => crate::geo::Bbox::parse(expected, "").is_ok_and(|b| crate::geo::within_box(actual, &b)),
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn parses_nested_filters() {
        let f = Filter::parse(&json!({"_or": [{"price": {"_gt": 10}}, {"status": {"_eq": "x"}}]}))
            .unwrap();
        assert!(matches!(f, Filter::Or(ref v) if v.len() == 2));
    }

    #[test]
    fn rejects_unknown_operators_and_deep_nesting() {
        assert!(Filter::parse(&json!({"a": {"_regex": ".*"}})).is_err());
        let mut deep = json!({"a": {"_eq": 1}});
        for _ in 0..10 {
            deep = json!({"_and": [deep]});
        }
        assert!(Filter::parse(&deep).is_err());
    }

    #[test]
    fn parses_relational_filters() {
        let f = Filter::parse(&json!({"author": {"name": {"_eq": "Sara"}}})).unwrap();
        assert!(
            matches!(f, Filter::Rel { ref field, quant: Quant::Some, .. } if field == "author")
        );
        let f = Filter::parse(&json!({"comments": {"_none": {"body": {"_contains": "spam"}}}}))
            .unwrap();
        assert!(matches!(
            f,
            Filter::Rel {
                quant: Quant::None,
                ..
            }
        ));
        assert!(
            Filter::parse(&json!({"a": {"_eq": 1, "b": {"_eq": 2}}})).is_err(),
            "cannot mix ops and fields"
        );
    }

    #[test]
    fn matches_documents_in_memory() {
        let doc = json!({"$trigger": {"payload": {"total": 1500, "status": "paid", "tags": ["vip", "web"],
                          "customer": {"country": "SA"}}}, "lines": [{"qty": 1}, {"qty": 5}]});
        let f = |v: Value| matches(&Filter::parse(&v).unwrap(), &doc);
        assert!(f(
            json!({"$trigger": {"payload": {"total": {"_gt": 1000}}}})
        ));
        assert!(!f(
            json!({"$trigger": {"payload": {"total": {"_lte": 1000}}}})
        ));
        assert!(f(
            json!({"$trigger": {"payload": {"customer": {"country": {"_in": ["SA", "AE"]}}}}})
        ));
        assert!(f(
            json!({"$trigger": {"payload": {"tags": {"_contains": "vip"}}}})
        ));
        assert!(f(json!({"lines": {"_some": {"qty": {"_gte": 5}}}})));
        assert!(f(json!({"lines": {"_none": {"qty": {"_gt": 9}}}})));
        assert!(f(
            json!({"_or": [{"missing": {"_nnull": true}}, {"$trigger": {"payload": {"status": {"_eq": "paid"}}}}]})
        ));
        assert!(
            f(json!({"$trigger": {"payload": {"total": {"_eq": "1500"}}}})),
            "numbers compare loosely"
        );
    }

    #[test]
    fn resolves_variables() {
        let f = Filter::parse(&json!({"owner_id": {"_eq": "$CURRENT_USER"}})).unwrap();
        let vars = Variables {
            current_user: Some(7),
            ..Default::default()
        };
        assert_eq!(
            f.resolve(&vars),
            Filter::Cond {
                field: "owner_id".into(),
                op: Op::Eq,
                value: json!(7)
            }
        );
    }
}
