//! Plugins: packaged JavaScript operations installed at run time.
//!
//! A plugin is a JSON manifest (built with `@majan/plugin-sdk`) holding named
//! operations. Each operation declares a typed input contract (the same one
//! custom endpoints use) and a JavaScript function body that runs in the
//! flow script sandbox: no network, files, environment, real clock or data
//! access. A plugin computes; flows and endpoints call it and do the data
//! work through the normal permission checks.
//!
//! - In a flow: `{"op": "plugin", "plugin": "saudi_tools", "operation": "vat", "input": {...}}`.
//!   Only `input` is template-rendered; the plugin's code never is.
//! - In a custom endpoint: `{"type": "plugin", "plugin": "...", "operation": "..."}`
//!   receives the endpoint's validated input.
//!
//! A plugin may also carry a `panel` section (field interfaces, layouts and
//! modules for the admin panel, see [`crate::panel_ext`]). A plugin with a
//! panel section may hold no operations.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::endpoint::{InputField, validate_contract};
use crate::error::{CoreError, CoreResult};
use crate::ident::Ident;
use crate::panel_ext::Panel;

/// Manifest format this server understands.
pub const FORMAT: u32 = 1;
/// Most operations one plugin may hold.
pub const MAX_OPERATIONS: usize = 50;
/// Largest total source of all operations of one plugin.
pub const MAX_TOTAL_SOURCE_BYTES: usize = 512 * 1024;
/// Most input fields one operation may declare.
pub const MAX_INPUT_FIELDS: usize = 50;

fn format_v1() -> u32 {
    FORMAT
}

fn javascript() -> String {
    "javascript".into()
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Plugin {
    #[serde(default = "format_v1")]
    pub format: u32,
    pub id: String,
    /// `major.minor.patch`.
    pub version: String,
    /// Display name per locale.
    #[serde(default)]
    pub name: BTreeMap<String, String>,
    #[serde(default)]
    pub description: BTreeMap<String, String>,
    #[serde(default)]
    pub author: Option<String>,
    #[serde(default)]
    pub operations: BTreeMap<String, Operation>,
    /// Panel extensions, run only in sandboxed frames.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub panel: Option<Panel>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Operation {
    #[serde(default)]
    pub label: BTreeMap<String, String>,
    #[serde(default)]
    pub description: BTreeMap<String, String>,
    /// Input contract; unknown keys are dropped before the code runs.
    #[serde(default)]
    pub input: BTreeMap<String, InputField>,
    #[serde(default = "javascript")]
    pub language: String,
    /// Function body: `input` is the validated input, `return` gives the result.
    pub source: String,
    /// Wall-clock budget, capped like a flow script step.
    #[serde(default)]
    pub timeout_ms: Option<u64>,
}

fn bad<T>(m: String) -> CoreResult<T> {
    Err(CoreError::InvalidConfig(m))
}

/// True for `major.minor.patch` with numeric parts.
pub fn valid_version(v: &str) -> bool {
    let parts: Vec<&str> = v.split('.').collect();
    parts.len() == 3
        && parts
            .iter()
            .all(|p| !p.is_empty() && p.len() <= 6 && p.bytes().all(|b| b.is_ascii_digit()))
}

impl Plugin {
    /// Checks a manifest before it is installed.
    pub fn validate(&self) -> CoreResult<()> {
        if self.format != FORMAT {
            return bad(format!(
                "plugin format {} is not supported (this server reads format {FORMAT})",
                self.format
            ));
        }
        Ident::parse_user(&self.id)?;
        if !valid_version(&self.version) {
            return bad(format!(
                "plugin version `{}` must look like 1.2.3",
                self.version
            ));
        }
        if self.operations.is_empty() && self.panel.is_none() {
            return bad("a plugin needs at least one operation or a panel section".into());
        }
        if let Some(panel) = &self.panel {
            panel.validate()?;
        }
        if self.operations.len() > MAX_OPERATIONS {
            return bad(format!(
                "a plugin may hold at most {MAX_OPERATIONS} operations"
            ));
        }
        let mut total = 0;
        for (name, op) in &self.operations {
            Ident::parse(name)?;
            crate::script::validate(&op.language, &op.source)
                .map_err(|e| CoreError::InvalidConfig(format!("operation `{name}`: {e}")))?;
            total += op.source.len();
            if op.input.len() > MAX_INPUT_FIELDS {
                return bad(format!(
                    "operation `{name}` declares more than {MAX_INPUT_FIELDS} inputs"
                ));
            }
            for field in op.input.keys() {
                Ident::parse(field)?;
            }
            if op
                .timeout_ms
                .is_some_and(|t| t == 0 || t > crate::script::MAX_TIMEOUT_MS)
            {
                return bad(format!(
                    "operation `{name}`: timeout_ms must be 1-{}",
                    crate::script::MAX_TIMEOUT_MS
                ));
            }
        }
        if total > MAX_TOTAL_SOURCE_BYTES {
            return bad(format!(
                "plugin source is larger than {MAX_TOTAL_SOURCE_BYTES} bytes"
            ));
        }
        for text in self.name.values().chain(self.description.values()) {
            if text.chars().count() > 500 {
                return bad("plugin name and description are limited to 500 characters".into());
            }
        }
        Ok(())
    }

    pub fn operation(&self, name: &str) -> CoreResult<&Operation> {
        self.operations.get(name).ok_or_else(|| {
            CoreError::InvalidConfig(format!("plugin `{}` has no operation `{name}`", self.id))
        })
    }
}

impl Operation {
    /// The input the code receives: `raw` (an object, or null for none)
    /// checked against the contract.
    pub fn check_input(
        &self,
        raw: &Value,
        default_country: &str,
    ) -> CoreResult<Map<String, Value>> {
        let empty = Map::new();
        let map = match raw {
            Value::Null => &empty,
            Value::Object(m) => m,
            _ => {
                return Err(CoreError::InvalidValue {
                    field: "input".into(),
                    reason: "must be an object".into(),
                });
            }
        };
        validate_contract(&self.input, map, default_country)
    }
}

/// Checks a `plugin.operation` reference from a flow step or endpoint.
pub fn check_reference(plugin: &str, operation: &str) -> CoreResult<()> {
    Ident::parse_user(plugin)?;
    Ident::parse(operation)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn sample() -> Plugin {
        serde_json::from_value(json!({
            "id": "saudi_tools", "version": "1.0.0",
            "name": {"ar": "أدوات سعودية", "en": "Saudi tools"},
            "operations": {
                "vat": {
                    "input": {"amount": {"type": "number", "required": true, "min": 0}},
                    "source": "return { vat: input.amount * 0.15 };"
                }
            }
        }))
        .unwrap()
    }

    #[test]
    fn valid_manifest_passes() {
        sample().validate().unwrap();
        assert_eq!(sample().format, FORMAT);
        assert_eq!(sample().operation("vat").unwrap().language, "javascript");
    }

    #[test]
    fn rejects_bad_manifests() {
        let mut p = sample();
        p.version = "1.0".into();
        assert!(p.validate().is_err());
        let mut p = sample();
        p.id = "majan_core".into();
        assert!(p.validate().is_err(), "system prefix is reserved");
        let mut p = sample();
        p.format = 2;
        assert!(p.validate().is_err());
        let mut p = sample();
        p.operations.clear();
        assert!(p.validate().is_err());
        let mut p = sample();
        p.operations.get_mut("vat").unwrap().language = "python".into();
        assert!(p.validate().is_err());
        let mut p = sample();
        p.operations.get_mut("vat").unwrap().timeout_ms = Some(60_000);
        assert!(p.validate().is_err());
        let mut p = sample();
        let op = p.operations.remove("vat").unwrap();
        p.operations.insert("Bad Name".into(), op);
        assert!(p.validate().is_err());
    }

    #[test]
    fn input_follows_the_contract() {
        let p = sample();
        let op = p.operation("vat").unwrap();
        let out = op
            .check_input(&json!({"amount": "100", "extra": 1}), "SA")
            .unwrap();
        assert_eq!(out, json!({"amount": 100.0}).as_object().unwrap().clone());
        assert!(op.check_input(&json!({}), "SA").is_err(), "required");
        assert!(op.check_input(&json!({"amount": -1}), "SA").is_err(), "min");
        assert!(op.check_input(&json!([1]), "SA").is_err(), "not an object");
        assert!(p.operation("nope").is_err());
    }

    #[test]
    fn panel_sections_are_validated() {
        let mut p = sample();
        p.panel = Some(
            serde_json::from_value(json!({
                "access": {"read": ["*"], "write": ["articles"]},
                "interfaces": {"stars": {"label": {"en": "Stars"}, "types": ["integer"], "source": "x"}}
            }))
            .unwrap(),
        );
        p.validate().unwrap();
        let back: Plugin = serde_json::from_value(serde_json::to_value(&p).unwrap()).unwrap();
        assert_eq!(back, p, "the panel round-trips");
        // A panel-only plugin needs no operations.
        p.operations.clear();
        p.validate().unwrap();
        // A bad panel section refuses the plugin.
        p.panel.as_mut().unwrap().interfaces.get_mut("stars").unwrap().types.clear();
        assert!(p.validate().is_err());
        // Without a panel, the manifest serializes as before.
        assert!(serde_json::to_value(sample()).unwrap().get("panel").is_none());
        let none: Plugin = serde_json::from_value(json!({"id": "x", "version": "1.0.0"})).unwrap();
        assert!(none.validate().is_err(), "no operations and no panel");
    }

    #[test]
    fn versions() {
        assert!(valid_version("0.1.10"));
        assert!(!valid_version("1.2"));
        assert!(!valid_version("1.2.x"));
        assert!(!valid_version("1..2"));
    }
}
