//! Panel text overrides: super admins replace the panel's own strings per
//! language (`{"ar": {"nav.content": "الكتالوج"}}`), stored in system
//! settings (`ui_strings`). The panel renders them as plain text.
use std::collections::BTreeMap;

use crate::error::{CoreError, CoreResult};

pub type Strings = BTreeMap<String, BTreeMap<String, String>>;

pub const MAX_ENTRIES: usize = 3_000;
pub const MAX_KEY: usize = 120;
pub const MAX_VALUE: usize = 1_000;

fn bad(m: String) -> CoreError {
    CoreError::InvalidConfig(format!("settings: panel text: {m}"))
}

/// A dotted i18n key: segments of `[a-z0-9_]`, as the panel's locale files use.
pub fn valid_key(k: &str) -> bool {
    (1..=MAX_KEY).contains(&k.len())
        && k.split('.')
            .all(|s| !s.is_empty() && s.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_'))
}

pub fn check(s: &Strings) -> CoreResult<()> {
    let mut total = 0;
    for (locale, entries) in s {
        if !crate::settings::valid_locale(locale) {
            return Err(bad(format!("`{locale}` is not a language code")));
        }
        total += entries.len();
        for (key, value) in entries {
            if !valid_key(key) {
                return Err(bad(format!("`{key}` is not a text key")));
            }
            let n = value.chars().count();
            if n == 0 || n > MAX_VALUE {
                return Err(bad(format!("`{key}` must have 1 to {MAX_VALUE} characters")));
            }
            if value.chars().any(|c| c.is_control() && c != '\n') {
                return Err(bad(format!("`{key}` holds control characters")));
            }
        }
    }
    if total > MAX_ENTRIES {
        return Err(bad(format!("at most {MAX_ENTRIES} texts")));
    }
    Ok(())
}

/// Drops empty languages, so removing a language's last text removes the language.
pub fn tidy(mut s: Strings) -> Strings {
    s.retain(|_, e| !e.is_empty());
    s
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn strings(v: serde_json::Value) -> Strings {
        serde_json::from_value(v).unwrap()
    }

    #[test]
    fn checks_keys_and_values() {
        assert!(check(&strings(json!({"ar": {"nav.content": "الكتالوج", "history.count_one": "نسخة {{count}}"}, "en": {}}))).is_ok());
        for bad in [
            json!({"zz-zzzz-1": {"nav.content": "x"}}),
            json!({"ar": {"Nav.content": "x"}}),
            json!({"ar": {"nav..content": "x"}}),
            json!({"ar": {"nav.content": ""}}),
            json!({"ar": {"nav.content": "a\u{0}b"}}),
            json!({"ar": {"nav.content": "x".repeat(MAX_VALUE + 1)}}),
        ] {
            assert!(check(&strings(bad.clone())).is_err(), "{bad}");
        }
        assert!(check(&strings(json!({"ar": {"a": "line\nnext"}}))).is_ok());
    }

    #[test]
    fn tidy_drops_empty_languages() {
        let s = tidy(strings(json!({"ar": {}, "en": {"a": "b"}})));
        assert_eq!(s.keys().collect::<Vec<_>>(), ["en"]);
    }
}
