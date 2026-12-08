//! Folders that group collections in the panel's content sidebar.
//!
//! Stored in system settings (`content_folders`). A folder lists collection
//! names in the order they are shown; a collection sits in at most one
//! folder, and the ones in none are listed after the folders. Names are only
//! checked for shape, so dropping a collection never makes the settings
//! invalid: [`for_viewer`] leaves out the names a reader cannot see.
use std::collections::{BTreeMap, HashSet};

use serde::{Deserialize, Serialize};

use crate::error::{CoreError, CoreResult};
use crate::ident::Ident;

pub const MAX_FOLDERS: usize = 50;
pub const MAX_COLLECTIONS: usize = 500;
pub const MAX_LABEL: usize = 60;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Folder {
    /// Stable id (`[a-z0-9_-]`, 1 to 40).
    pub key: String,
    /// Name per language; the key is shown when none fits.
    #[serde(default)]
    pub labels: BTreeMap<String, String>,
    /// A lucide icon name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon: Option<String>,
    #[serde(default)]
    pub collections: Vec<String>,
}

fn bad(m: String) -> CoreError {
    CoreError::InvalidConfig(format!("settings: content folders: {m}"))
}

fn valid_key(k: &str) -> bool {
    (1..=40).contains(&k.len())
        && k.bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-' || b == b'_')
}

pub fn check(folders: &[Folder]) -> CoreResult<()> {
    if folders.len() > MAX_FOLDERS {
        return Err(bad(format!("at most {MAX_FOLDERS} folders")));
    }
    let mut keys = HashSet::new();
    let mut placed = HashSet::new();
    let mut total = 0;
    for f in folders {
        if !valid_key(&f.key) {
            return Err(bad(format!("`{}` is not a key: lowercase letters, digits, - and _", f.key)));
        }
        if !keys.insert(f.key.as_str()) {
            return Err(bad(format!("`{}` is listed twice", f.key)));
        }
        for (locale, label) in &f.labels {
            if !crate::settings::valid_locale(locale) {
                return Err(bad(format!("`{locale}` is not a language code")));
            }
            let n = label.chars().count();
            if n == 0 || n > MAX_LABEL || label.trim() != label {
                return Err(bad(format!("names have 1 to {MAX_LABEL} characters")));
            }
        }
        if f.icon.as_deref().is_some_and(|i| !valid_key(i)) {
            return Err(bad(format!("`{}` has an invalid icon", f.key)));
        }
        total += f.collections.len();
        for c in &f.collections {
            if Ident::parse_user(c).is_err() {
                return Err(bad(format!("`{c}` is not a collection")));
            }
            if !placed.insert(c.as_str()) {
                return Err(bad(format!("`{c}` is in more than one folder")));
            }
        }
    }
    if total > MAX_COLLECTIONS {
        return Err(bad(format!("at most {MAX_COLLECTIONS} collections in folders")));
    }
    Ok(())
}

/// The folders as a reader sees them: only collections they may see, and no
/// empty folders unless `keep_empty` (super admins, who arrange them).
pub fn for_viewer(folders: &[Folder], visible: impl Fn(&str) -> bool, keep_empty: bool) -> Vec<Folder> {
    folders
        .iter()
        .map(|f| Folder { collections: f.collections.iter().filter(|c| visible(c)).cloned().collect(), ..f.clone() })
        .filter(|f| keep_empty || !f.collections.is_empty())
        .collect()
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn folders(v: serde_json::Value) -> Vec<Folder> {
        serde_json::from_value(v).unwrap()
    }

    #[test]
    fn checks_shape() {
        let ok = folders(json!([
            {"key": "shop", "labels": {"ar": "المتجر", "en": "Shop"}, "icon": "shopping-cart", "collections": ["products", "orders"]},
            {"key": "blog", "collections": []}
        ]));
        assert!(check(&ok).is_ok());
        for bad in [
            json!([{"key": "Shop"}]),
            json!([{"key": "a"}, {"key": "a"}]),
            json!([{"key": "a", "labels": {"ar": ""}}]),
            json!([{"key": "a", "labels": {"ar": " x"}}]),
            json!([{"key": "a", "labels": {"xx-yyyy-1": "x"}}]),
            json!([{"key": "a", "icon": "<svg>"}]),
            json!([{"key": "a", "collections": ["majan_users"]}]),
            json!([{"key": "a", "collections": ["Bad name"]}]),
            json!([{"key": "a", "collections": ["posts"]}, {"key": "b", "collections": ["posts"]}]),
        ] {
            assert!(check(&folders(bad.clone())).is_err(), "{bad}");
        }
        assert!(serde_json::from_value::<Vec<Folder>>(json!([{"key": "a", "extra": 1}])).is_err());
    }

    #[test]
    fn readers_see_only_their_collections() {
        let f = folders(json!([
            {"key": "shop", "collections": ["products", "orders", "gone"]},
            {"key": "hr", "collections": ["salaries"]},
            {"key": "empty", "collections": []}
        ]));
        let staff = for_viewer(&f, |c| c == "products" || c == "orders", false);
        assert_eq!(staff.len(), 1);
        assert_eq!(staff[0].collections, ["products", "orders"]);
        let admin = for_viewer(&f, |c| c != "gone", true);
        assert_eq!(admin.iter().map(|x| x.key.as_str()).collect::<Vec<_>>(), ["shop", "hr", "empty"]);
        assert_eq!(admin[0].collections, ["products", "orders"]);
    }
}
