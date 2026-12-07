//! Translatable fields, inspired by spatie/laravel-translatable.
//!
//! A translatable field stores every translation in one `jsonb` column:
//! `{"ar": "...", "en": "..."}`. Compared with a separate translations table
//! (the Directus approach) this needs no joins, no junction collection and no
//! extra requests, and it still supports filtering, sorting and search per locale.
//!
//! Reading:
//! - `?locale=ar`  returns plain strings, resolved through the fallback chain
//!   (`ar` → `en` → first non-empty value);
//! - `?locale=*`   (or no locale) returns the full translation object.
//!
//! Writing:
//! - send an object `{"ar": "...", "en": "..."}` to set several locales;
//! - send a string with `?locale=ar` to set only that locale;
//! - updates MERGE into the stored object, so other locales are never lost;
//! - `null` for a locale removes that translation;
//! - `required` locales must be present on create and cannot be removed.

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::error::{CoreError, CoreResult};

/// Per-field translation settings.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct TranslationSpec {
    /// Locales that must always have a value, e.g. ["ar"].
    #[serde(default)]
    pub required: Vec<String>,
    /// Restrict the field to these locales (empty = every project locale).
    #[serde(default)]
    pub only: Vec<String>,
    /// Max characters per translation.
    #[serde(default)]
    pub max_length: Option<usize>,
}

/// Locale settings for one request.
#[derive(Debug, Clone, PartialEq)]
pub struct LocaleContext {
    /// Requested locale; `None` means "return every translation".
    pub locale: Option<String>,
    /// Fallback order, e.g. ["en"] (the requested locale is always tried first).
    pub fallback: Vec<String>,
    /// Locales enabled in the project.
    pub available: Vec<String>,
}

impl Default for LocaleContext {
    fn default() -> Self {
        Self {
            locale: None,
            fallback: vec!["en".into()],
            available: vec!["ar".into(), "en".into()],
        }
    }
}

impl LocaleContext {
    pub fn new(
        requested: Option<&str>,
        available: Vec<String>,
        default_locale: &str,
    ) -> CoreResult<Self> {
        let locale = match requested {
            None | Some("*") | Some("") => None,
            Some(l) if available.iter().any(|a| a == l) => Some(l.to_owned()),
            Some(l) => {
                return Err(CoreError::InvalidValue {
                    field: "locale".into(),
                    reason: format!("unknown locale `{l}`"),
                });
            }
        };
        let mut fallback = vec![default_locale.to_owned()];
        fallback.extend(available.iter().filter(|a| *a != default_locale).cloned());
        Ok(Self {
            locale,
            fallback,
            available,
        })
    }

    /// Lookup order: requested locale, then fallbacks, without duplicates.
    pub fn chain(&self) -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        for l in self.locale.iter().chain(self.fallback.iter()) {
            if !out.contains(l) {
                out.push(l.clone());
            }
        }
        out
    }

    /// Locale used when a filter/sort targets a translatable field.
    pub fn query_locale(&self) -> &str {
        self.locale
            .as_deref()
            .or(self.fallback.first().map(String::as_str))
            .unwrap_or("en")
    }

    /// Normalizes a write into a `{locale: value}` patch, validating it.
    pub fn translation_patch(
        &self,
        field: &str,
        spec: &TranslationSpec,
        value: &Value,
        creating: bool,
    ) -> CoreResult<Map<String, Value>> {
        let bad = |reason: String| CoreError::InvalidValue {
            field: field.into(),
            reason,
        };
        let patch: Map<String, Value> = match value {
            Value::Object(o) => o.clone(),
            Value::String(_) | Value::Null => {
                let locale = self
                    .locale
                    .clone()
                    .ok_or_else(|| bad("send an object of translations or pass ?locale=".into()))?;
                Map::from_iter([(locale, value.clone())])
            }
            _ => return Err(bad("expected text or an object of translations".into())),
        };
        let allowed: &[String] = if spec.only.is_empty() {
            &self.available
        } else {
            &spec.only
        };
        for (locale, text) in &patch {
            if !allowed.contains(locale) {
                return Err(bad(format!(
                    "locale `{locale}` is not enabled for this field"
                )));
            }
            match text {
                Value::String(s) => {
                    if spec.max_length.is_some_and(|m| s.chars().count() > m) {
                        return Err(bad(format!("`{locale}` translation is too long")));
                    }
                }
                Value::Null if spec.required.contains(locale) => {
                    return Err(bad(format!("`{locale}` translation is required")));
                }
                Value::Null => {}
                _ => return Err(bad(format!("`{locale}` translation must be text"))),
            }
        }
        if creating {
            for r in &spec.required {
                let present = patch
                    .get(r)
                    .and_then(Value::as_str)
                    .is_some_and(|s| !s.trim().is_empty());
                if !present {
                    return Err(bad(format!("`{r}` translation is required")));
                }
            }
        }
        Ok(patch)
    }
}

/// Resolves a stored translation object to one string through the chain.
/// Used by flows/templates and any Rust-side rendering.
pub fn resolve<'a>(value: &'a Value, chain: &[String]) -> Option<&'a str> {
    let obj = value.as_object()?;
    chain
        .iter()
        .find_map(|l| obj.get(l).and_then(Value::as_str).filter(|s| !s.is_empty()))
        .or_else(|| {
            obj.values()
                .find_map(|v| v.as_str().filter(|s| !s.is_empty()))
        })
}

/// Locales that are missing a translation (for "needs translation" views).
pub fn missing(value: &Value, locales: &[String]) -> Vec<String> {
    locales
        .iter()
        .filter(|l| {
            value
                .get(l.as_str())
                .and_then(Value::as_str)
                .is_none_or(|s| s.trim().is_empty())
        })
        .cloned()
        .collect()
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn ctx(locale: Option<&str>) -> LocaleContext {
        LocaleContext::new(locale, vec!["ar".into(), "en".into(), "fr".into()], "ar").unwrap()
    }

    #[test]
    fn builds_fallback_chain() {
        assert_eq!(ctx(Some("fr")).chain(), vec!["fr", "ar", "en"]);
        assert_eq!(ctx(None).chain(), vec!["ar", "en", "fr"]);
        assert!(LocaleContext::new(Some("xx"), vec!["ar".into()], "ar").is_err());
    }

    #[test]
    fn resolves_with_fallback() {
        let v = json!({"ar": "", "en": "Pen"});
        assert_eq!(resolve(&v, &ctx(Some("ar")).chain()), Some("Pen"));
        assert_eq!(missing(&v, &["ar".into(), "en".into()]), vec!["ar"]);
    }

    #[test]
    fn validates_writes() {
        let spec = TranslationSpec {
            required: vec!["ar".into()],
            only: vec![],
            max_length: Some(5),
        };
        let c = ctx(Some("en"));
        assert_eq!(
            c.translation_patch("t", &spec, &json!("Pen"), false)
                .unwrap(),
            json!({"en": "Pen"}).as_object().unwrap().clone()
        );
        assert!(
            c.translation_patch("t", &spec, &json!("Pen"), true)
                .is_err(),
            "ar is required on create"
        );
        assert!(
            c.translation_patch("t", &spec, &json!({"ar": null}), false)
                .is_err(),
            "cannot remove required"
        );
        assert!(
            c.translation_patch("t", &spec, &json!({"de": "x"}), false)
                .is_err(),
            "unknown locale"
        );
        assert!(
            c.translation_patch("t", &spec, &json!({"ar": "toolong"}), false)
                .is_err()
        );
        assert!(
            ctx(None)
                .translation_patch("t", &spec, &json!("x"), false)
                .is_err(),
            "string needs ?locale"
        );
    }
}
