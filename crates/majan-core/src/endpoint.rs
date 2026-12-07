//! Custom API endpoints, built from the panel without deploying code.
//!
//! An endpoint declares its route, who may call it, a typed input contract,
//! rate limits and caching, and what it does:
//! - `flow`:  run a flow synchronously and return its output (full power: any
//!   operation, branching, external calls, transactions);
//! - `query`: a read with templated filters (fast path, no flow needed);
//! - `aggregate`: a dashboard-style aggregate;
//! - `rust`: a handler compiled into the server (`services/extensions.rs`);
//! - `plugin`: an operation of a plugin installed at run time (`plugin`).
//!
//! Endpoints are served under `/api/v1/x/...` so they can never shadow a
//! built-in route. They get an OpenAPI description automatically.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::error::{CoreError, CoreResult};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "UPPERCASE")]
pub enum Method {
    Get,
    Post,
    Put,
    Patch,
    Delete,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum EndpointAuth {
    Public,
    /// Any authenticated application user.
    AppUser,
    /// Panel users only.
    Admin,
    /// Server-to-server API key.
    ApiKey,
    /// Caller must hold at least one of these policies.
    Policies {
        any_of: Vec<String>,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum InputType {
    String,
    Integer,
    Number,
    Boolean,
    Phone,
    Email,
    Object,
    Array,
}

/// One field of the input contract (query string, route params and body are merged).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct InputField {
    #[serde(rename = "type")]
    pub kind: InputType,
    #[serde(default)]
    pub required: bool,
    #[serde(default)]
    pub min: Option<f64>,
    #[serde(default)]
    pub max: Option<f64>,
    #[serde(default)]
    pub one_of: Vec<Value>,
    #[serde(default)]
    pub default: Option<Value>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Handler {
    Flow {
        flow: String,
    },
    Query {
        collection: String,
        #[serde(default)]
        query: Value,
    },
    Aggregate {
        query: Value,
    },
    Rust {
        name: String,
    },
    /// An operation of an installed plugin, given the validated input.
    Plugin {
        plugin: String,
        operation: String,
    },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RateLimit {
    pub per_minute: u32,
    /// Key the limit by `ip`, `user` or `api_key`.
    #[serde(default = "by_ip")]
    pub by: String,
}

fn by_ip() -> String {
    "ip".into()
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Endpoint {
    pub id: String,
    pub method: Method,
    /// e.g. `/orders/{id}/summary`
    pub path: String,
    pub auth: EndpointAuth,
    #[serde(default)]
    pub input: BTreeMap<String, InputField>,
    pub handler: Handler,
    #[serde(default)]
    pub rate_limit: Option<RateLimit>,
    /// Cache successful GET responses per caller for this many seconds.
    #[serde(default)]
    pub cache_seconds: Option<u32>,
    /// Optional response template (flow template syntax) applied to the handler output.
    #[serde(default)]
    pub response: Option<Value>,
    #[serde(default)]
    pub description: BTreeMap<String, String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Segment {
    Static(String),
    Param(String),
}

fn parse_path(path: &str) -> CoreResult<Vec<Segment>> {
    if !path.starts_with('/') || path.len() > 200 {
        return Err(CoreError::InvalidConfig(format!(
            "invalid endpoint path `{path}`"
        )));
    }
    path.split('/')
        .filter(|s| !s.is_empty())
        .map(|s| {
            if let Some(name) = s.strip_prefix('{').and_then(|s| s.strip_suffix('}')) {
                crate::ident::Ident::parse(name).map(|_| Segment::Param(name.to_owned()))
            } else if s
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-' || b == b'_')
            {
                Ok(Segment::Static(s.to_owned()))
            } else {
                Err(CoreError::InvalidConfig(format!(
                    "invalid path segment `{s}`"
                )))
            }
        })
        .collect()
}

impl Endpoint {
    pub fn validate(&self) -> CoreResult<()> {
        let segs = parse_path(&self.path)?;
        if segs.is_empty() {
            return Err(CoreError::InvalidConfig(
                "endpoint path cannot be empty".into(),
            ));
        }
        for s in &segs {
            if let Segment::Param(p) = s {
                if !self.input.contains_key(p) {
                    return Err(CoreError::InvalidConfig(format!(
                        "route param `{p}` needs an input field"
                    )));
                }
            }
        }
        if self.cache_seconds.is_some() && self.method != Method::Get {
            return Err(CoreError::InvalidConfig(
                "only GET endpoints can be cached".into(),
            ));
        }
        Ok(())
    }

    /// Validates and normalizes the merged input; unknown keys are dropped.
    pub fn validate_input(
        &self,
        raw: &Map<String, Value>,
        default_country: &str,
    ) -> CoreResult<Map<String, Value>> {
        validate_contract(&self.input, raw, default_country)
    }
}

/// Validates and normalizes `raw` against an input contract (endpoints and
/// plugin operations share it); unknown keys are dropped.
pub fn validate_contract(
    contract: &BTreeMap<String, InputField>,
    raw: &Map<String, Value>,
    default_country: &str,
) -> CoreResult<Map<String, Value>> {
    let mut out = Map::new();
    for (name, spec) in contract {
        let value = match raw.get(name).filter(|v| !v.is_null()) {
            Some(v) => v.clone(),
            None => match &spec.default {
                Some(d) => d.clone(),
                None if spec.required => {
                    return Err(CoreError::InvalidValue {
                        field: name.clone(),
                        reason: "required".into(),
                    });
                }
                None => continue,
            },
        };
        let bad = |r: &str| CoreError::InvalidValue {
            field: name.clone(),
            reason: r.into(),
        };
        let value = match spec.kind {
            InputType::String => Value::String(
                value
                    .as_str()
                    .ok_or_else(|| bad("expected text"))?
                    .to_owned(),
            ),
            // Route params and query strings arrive as text; accept numeric strings.
            InputType::Integer => Value::from(
                value
                    .as_i64()
                    .or_else(|| value.as_str().and_then(|s| s.parse().ok()))
                    .ok_or_else(|| bad("expected integer"))?,
            ),
            InputType::Number => Value::from(
                value
                    .as_f64()
                    .or_else(|| value.as_str().and_then(|s| s.parse().ok()))
                    .ok_or_else(|| bad("expected number"))?,
            ),
            InputType::Boolean => Value::Bool(
                value
                    .as_bool()
                    .or_else(|| value.as_str().and_then(|s| s.parse().ok()))
                    .ok_or_else(|| bad("expected boolean"))?,
            ),
            InputType::Phone => Value::String(crate::auth::normalize_phone(
                value.as_str().ok_or_else(|| bad("expected phone"))?,
                default_country,
            )?),
            InputType::Email => {
                let s = value
                    .as_str()
                    .ok_or_else(|| bad("expected email"))?
                    .trim()
                    .to_lowercase();
                let ok = s.len() <= 254
                    && s.split_once('@').is_some_and(|(l, d)| {
                        !l.is_empty() && d.contains('.') && !d.starts_with('.')
                    });
                if !ok {
                    return Err(bad("invalid email"));
                }
                Value::String(s)
            }
            InputType::Object if value.is_object() => value,
            InputType::Array if value.is_array() => value,
            InputType::Object | InputType::Array => return Err(bad("wrong type")),
        };
        let measure = match &value {
            Value::String(s) => Some(s.chars().count() as f64),
            Value::Number(n) => n.as_f64(),
            Value::Array(a) => Some(a.len() as f64),
            _ => None,
        };
        if let Some(m) = measure {
            if spec.min.is_some_and(|min| m < min) || spec.max.is_some_and(|max| m > max) {
                return Err(bad("out of range"));
            }
        }
        if !spec.one_of.is_empty() && !spec.one_of.contains(&value) {
            return Err(bad("not an allowed value"));
        }
        out.insert(name.clone(), value);
    }
    Ok(out)
}

/// Matches requests to endpoints; static segments beat params.
#[derive(Debug, Default)]
pub struct EndpointRouter {
    routes: Vec<(Method, Vec<Segment>, Endpoint)>,
}

impl EndpointRouter {
    pub fn build(endpoints: Vec<Endpoint>) -> CoreResult<Self> {
        let mut routes: Vec<(Method, Vec<Segment>, Endpoint)> = Vec::new();
        for e in endpoints {
            e.validate()?;
            let segs = parse_path(&e.path)?;
            let shape = |s: &[Segment]| {
                s.iter()
                    .map(|x| matches!(x, Segment::Param(_)))
                    .collect::<Vec<_>>()
            };
            if routes.iter().any(|(m, s, _)| {
                *m == e.method
                    && shape(s) == shape(&segs)
                    && s.iter().zip(&segs).all(|(a, b)| match (a, b) {
                        (Segment::Static(x), Segment::Static(y)) => x == y,
                        _ => true,
                    })
            }) {
                return Err(CoreError::InvalidConfig(format!(
                    "`{} {}` conflicts with another endpoint",
                    e.path, e.id
                )));
            }
            routes.push((e.method, segs, e));
        }
        // More static segments first, so `/orders/today` wins over `/orders/{id}`.
        routes.sort_by_key(|(_, s, _)| {
            std::cmp::Reverse(s.iter().filter(|x| matches!(x, Segment::Static(_))).count())
        });
        Ok(Self { routes })
    }

    pub fn find(&self, method: Method, path: &str) -> Option<(&Endpoint, Map<String, Value>)> {
        let parts: Vec<&str> = path.split('/').filter(|s| !s.is_empty()).collect();
        'routes: for (m, segs, e) in &self.routes {
            if *m != method || segs.len() != parts.len() {
                continue;
            }
            let mut params = Map::new();
            for (seg, part) in segs.iter().zip(&parts) {
                match seg {
                    Segment::Static(s) if s == part => {}
                    Segment::Static(_) => continue 'routes,
                    Segment::Param(p) => {
                        params.insert(p.clone(), Value::String((*part).to_owned()));
                    }
                }
            }
            return Some((e, params));
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn ep(v: Value) -> Endpoint {
        serde_json::from_value(v).unwrap()
    }

    fn order_summary() -> Endpoint {
        ep(json!({
            "id": "order_summary", "method": "GET", "path": "/orders/{id}/summary",
            "auth": {"type": "app_user"},
            "input": {"id": {"type": "integer", "required": true, "min": 1}},
            "handler": {"type": "flow", "flow": "order_summary"},
            "cache_seconds": 30
        }))
    }

    #[test]
    fn routes_with_params_and_static_priority() {
        let today = ep(
            json!({"id": "today", "method": "GET", "path": "/orders/today/summary",
            "auth": {"type": "admin"}, "handler": {"type": "rust", "name": "today"}}),
        );
        let r = EndpointRouter::build(vec![order_summary(), today]).unwrap();
        let (e, params) = r.find(Method::Get, "/orders/42/summary").unwrap();
        assert_eq!(e.id, "order_summary");
        assert_eq!(params["id"], json!("42"));
        assert_eq!(
            r.find(Method::Get, "/orders/today/summary").unwrap().0.id,
            "today"
        );
        assert!(r.find(Method::Post, "/orders/42/summary").is_none());
    }

    #[test]
    fn detects_conflicts() {
        let dup = ep(
            json!({"id": "dup", "method": "GET", "path": "/orders/{order}/summary",
            "auth": {"type": "public"}, "input": {"order": {"type": "integer"}},
            "handler": {"type": "rust", "name": "x"}}),
        );
        assert!(EndpointRouter::build(vec![order_summary(), dup]).is_err());
    }

    #[test]
    fn validates_and_coerces_input() {
        let e = ep(json!({
            "id": "otp", "method": "POST", "path": "/otp/send", "auth": {"type": "public"},
            "input": {
                "phone": {"type": "phone", "required": true},
                "channel": {"type": "string", "one_of": ["sms", "whatsapp"], "default": "sms"},
                "id": {"type": "integer"}
            },
            "handler": {"type": "flow", "flow": "send_otp"},
            "rate_limit": {"per_minute": 3}
        }));
        e.validate().unwrap();
        let ok = e
            .validate_input(
                json!({"phone": "0551234567", "id": "7", "evil": 1})
                    .as_object()
                    .unwrap(),
                "966",
            )
            .unwrap();
        assert_eq!(
            ok,
            json!({"phone": "+966551234567", "channel": "sms", "id": 7})
                .as_object()
                .unwrap()
                .clone()
        );
        assert!(
            e.validate_input(json!({}).as_object().unwrap(), "966")
                .is_err()
        );
        assert!(
            e.validate_input(
                json!({"phone": "0551234567", "channel": "fax"})
                    .as_object()
                    .unwrap(),
                "966"
            )
            .is_err()
        );
    }

    #[test]
    fn rejects_bad_definitions() {
        let mut e = order_summary();
        e.path = "/orders/{id}/../x".into();
        assert!(e.validate().is_err());
        let mut e = order_summary();
        e.input.clear();
        assert!(e.validate().is_err(), "param without input field");
    }
}
