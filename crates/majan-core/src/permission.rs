//! Access control: deny by default, then grant per role, collection and action.
//!
//! A rule can narrow access three ways:
//! - **fields**  which columns may be read or written (field-level security)
//! - **filter**  which rows are visible or writable (row-level security), with
//!   variables such as `$CURRENT_USER`
//! - **presets** values forced on create (e.g. `owner_id = $CURRENT_USER`)
//!
//! Panel admins and application users are different principals with different
//! role sets; see [`Principal`].

use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::error::{CoreError, CoreResult};
use crate::filter::{Filter, Variables};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Action {
    Create,
    Read,
    Update,
    Delete,
}

/// Who is calling. Panel users and app users never share a table or a token.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Principal {
    /// A panel (back-office) user from `majan_admins`.
    Admin {
        id: i64,
        role: String,
        super_admin: bool,
    },
    /// An end user of the application from `users`.
    AppUser { id: i64, role: String },
    /// Unauthenticated request; uses the `public` role's rules.
    Public,
    /// A flow running with its own access policy (a service account).
    Service { policy: String },
}

impl Principal {
    pub fn role(&self) -> &str {
        match self {
            Principal::Admin { role, .. } | Principal::AppUser { role, .. } => role,
            Principal::Public => "public",
            Principal::Service { .. } => "service",
        }
    }

    pub fn id(&self) -> Option<i64> {
        match self {
            Principal::Admin { id, .. } | Principal::AppUser { id, .. } => Some(*id),
            Principal::Public | Principal::Service { .. } => None,
        }
    }
}

/// One stored grant (`majan_permissions` row), owned by an access policy
/// (see [`crate::access`]). `role` is kept for direct role grants; `"*"` = any.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Rule {
    #[serde(default = "any_role")]
    pub role: String,
    pub collection: String,
    pub action: Action,
    /// `None` or `["*"]` means every field.
    #[serde(default)]
    pub fields: Option<Vec<String>>,
    #[serde(default)]
    pub filter: Option<Value>,
    #[serde(default)]
    pub presets: Map<String, Value>,
}

fn any_role() -> String {
    "*".into()
}

/// The effective access for one request, consumed by the query compiler.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct AccessScope {
    /// `None` = all fields.
    pub readable_fields: Option<Vec<String>>,
    pub row_filter: Option<Filter>,
    pub presets: Map<String, Value>,
}

impl AccessScope {
    pub fn full() -> Self {
        Self::default()
    }

    pub fn can_read_field(&self, name: &str) -> bool {
        self.readable_fields
            .as_ref()
            .is_none_or(|f| f.iter().any(|x| x == name))
    }

    pub fn check_writable_fields<'a>(
        &self,
        mut keys: impl Iterator<Item = &'a String>,
    ) -> CoreResult<()> {
        if keys.all(|k| self.can_read_field(k)) {
            Ok(())
        } else {
            Err(CoreError::Forbidden)
        }
    }
}

/// Resolves the [`AccessScope`] for a principal. Pure: rules are passed in, so it
/// is trivially testable and cacheable (rules are loaded by a repository port).
pub struct PolicyEngine;

impl PolicyEngine {
    pub fn scope(
        principal: &Principal,
        rules: &[Rule],
        collection: &str,
        action: Action,
        vars: &Variables,
    ) -> CoreResult<AccessScope> {
        if let Principal::Admin {
            super_admin: true, ..
        } = principal
        {
            return Ok(AccessScope::full());
        }

        let matching: Vec<&Rule> = rules
            .iter()
            .filter(|r| {
                (r.role == "*" || r.role == principal.role())
                    && r.collection == collection
                    && r.action == action
            })
            .collect();
        if matching.is_empty() {
            return Err(CoreError::Forbidden); // deny by default
        }

        // Union of grants: any field allowed by one rule is allowed.
        let mut all_fields = false;
        let mut fields = BTreeSet::new();
        for r in &matching {
            match &r.fields {
                None => all_fields = true,
                Some(list) if list.iter().any(|f| f == "*") => all_fields = true,
                Some(list) => fields.extend(list.iter().cloned()),
            }
        }

        // Rows visible through any rule (OR); a rule without filter sees every row.
        let mut row_filter = None;
        if matching.iter().all(|r| r.filter.is_some()) {
            let parts = matching
                .iter()
                .map(|r| Filter::parse(r.filter.as_ref().unwrap()).map(|f| f.resolve(vars)))
                .collect::<CoreResult<Vec<_>>>()?;
            row_filter = Some(if parts.len() == 1 {
                parts.into_iter().next().unwrap()
            } else {
                Filter::Or(parts)
            });
        }

        let mut presets = Map::new();
        for r in &matching {
            for (k, v) in &r.presets {
                let resolved = match v.as_str() {
                    Some("$CURRENT_USER") => vars.current_user.map_or(Value::Null, Value::from),
                    Some("$CURRENT_TENANT") => vars.current_tenant.map_or(Value::Null, Value::from),
                    _ => v.clone(),
                };
                presets.insert(k.clone(), resolved);
            }
        }

        Ok(AccessScope {
            readable_fields: if all_fields {
                None
            } else {
                Some(fields.into_iter().collect())
            },
            row_filter,
            presets,
        })
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn rule(v: Value) -> Rule {
        serde_json::from_value(v).unwrap()
    }

    #[test]
    fn denies_by_default() {
        let p = Principal::AppUser {
            id: 1,
            role: "customer".into(),
        };
        assert_eq!(
            PolicyEngine::scope(&p, &[], "products", Action::Read, &Variables::default()),
            Err(CoreError::Forbidden)
        );
    }

    #[test]
    fn super_admin_bypasses_rules() {
        let p = Principal::Admin {
            id: 1,
            role: "admin".into(),
            super_admin: true,
        };
        assert!(PolicyEngine::scope(&p, &[], "x", Action::Delete, &Variables::default()).is_ok());
    }

    #[test]
    fn applies_field_row_and_preset_rules() {
        let p = Principal::AppUser {
            id: 7,
            role: "customer".into(),
        };
        let rules = vec![rule(json!({
            "role": "customer", "collection": "orders", "action": "read",
            "fields": ["id", "total"],
            "filter": {"owner_id": {"_eq": "$CURRENT_USER"}},
            "presets": {"owner_id": "$CURRENT_USER"}
        }))];
        let vars = Variables {
            current_user: Some(7),
            ..Default::default()
        };
        let s = PolicyEngine::scope(&p, &rules, "orders", Action::Read, &vars).unwrap();
        assert!(s.can_read_field("total"));
        assert!(!s.can_read_field("cost"));
        assert_eq!(s.presets.get("owner_id"), Some(&json!(7)));
        assert!(matches!(s.row_filter, Some(Filter::Cond { ref value, .. }) if value == &json!(7)));
    }

    #[test]
    fn rules_for_other_roles_do_not_leak() {
        let p = Principal::AppUser {
            id: 7,
            role: "customer".into(),
        };
        let rules = vec![rule(
            json!({"role": "editor", "collection": "orders", "action": "read"}),
        )];
        assert!(
            PolicyEngine::scope(&p, &rules, "orders", Action::Read, &Variables::default()).is_err()
        );
    }
}
