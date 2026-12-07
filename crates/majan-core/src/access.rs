//! Access Policies, Roles and User Policies.
//!
//! - A **Policy** is a reusable bundle of rules + guard-rails (IP allowlist,
//!   2FA requirement, time window, panel/app access flags).
//! - A **Role** groups users and may inherit from a parent role.
//! - Policies attach to roles **and directly to users** (user policies), so a
//!   one-off grant never needs a new role.
//!
//! Effective access = union of the policies of the user's roles (with
//! inheritance) + the user's own policies, after dropping any policy whose
//! guard-rails the current request does not satisfy.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use crate::error::{CoreError, CoreResult};
use crate::channel::ChannelGrant;
use crate::permission::Rule;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Policy {
    /// Taken from the URL when saving, so it may be omitted in request bodies.
    #[serde(default)]
    pub id: String,
    pub name: String,
    /// Grants every permission (still subject to guard-rails).
    #[serde(default)]
    pub admin_access: bool,
    /// May sign in to the panel.
    #[serde(default)]
    pub panel_access: bool,
    /// Request must come from one of these IPs / prefixes ("10.0.0.", "1.2.3.4"). Empty = any.
    #[serde(default)]
    pub ip_allowlist: Vec<String>,
    /// Policy applies only when the session passed a second factor.
    #[serde(default)]
    pub enforce_2fa: bool,
    /// Hours (UTC, 0-23) when the policy applies: [from, to). None = always.
    #[serde(default)]
    pub active_hours: Option<(u8, u8)>,
    #[serde(default)]
    pub rules: Vec<Rule>,
    /// WebSocket channels this policy grants (deny by default).
    #[serde(default)]
    pub channels: Vec<ChannelGrant>,
}

impl Policy {
    /// Checks a policy before it is stored.
    pub fn validate(&self) -> CoreResult<()> {
        let bad = |m: String| {
            Err(CoreError::InvalidConfig(format!(
                "policy `{}`: {m}",
                self.id
            )))
        };
        crate::ident::Ident::parse(&self.id)?;
        if self.name.trim().is_empty() || self.name.len() > 100 {
            return bad("a name of 1-100 characters is required".into());
        }
        for ip in &self.ip_allowlist {
            let ok = !ip.is_empty()
                && ip.len() <= 45
                && ip
                    .chars()
                    .all(|c| c.is_ascii_hexdigit() || c == '.' || c == ':');
            if !ok {
                return bad(format!("`{ip}` is not an IP address or prefix"));
            }
        }
        if let Some((from, to)) = self.active_hours {
            if from > 23 || to > 24 || from == to {
                return bad("active hours must be two different hours between 0 and 24".into());
            }
        }
        crate::channel::check_grants(&self.channels)?;
        if self.rules.len() > 1000 {
            return bad("too many rules".into());
        }
        for r in &self.rules {
            crate::ident::Ident::parse(&r.collection)?;
            if let Some(f) = &r.filter {
                crate::filter::Filter::parse(f)?;
            }
            for name in r.fields.iter().flatten() {
                if name != "*" {
                    crate::ident::Ident::parse(name)?;
                }
            }
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Role {
    pub name: String,
    #[serde(default)]
    pub parent: Option<String>,
    /// Policy ids attached to the role.
    #[serde(default)]
    pub policies: Vec<String>,
}

/// Facts about the current request used by guard-rails.
#[derive(Debug, Clone, Default)]
pub struct RequestFacts {
    pub ip: Option<String>,
    pub two_factor_passed: bool,
    pub utc_hour: u8,
}

/// The result: what this user may do right now.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct EffectiveAccess {
    pub admin_access: bool,
    pub panel_access: bool,
    pub policy_ids: BTreeSet<String>,
    pub rules: Vec<Rule>,
    pub channels: Vec<ChannelGrant>,
}

const MAX_ROLE_DEPTH: usize = 10;

/// Collects the role chain `role → parent → …`, rejecting cycles.
pub fn role_chain<'a>(roles: &'a BTreeMap<String, Role>, start: &str) -> CoreResult<Vec<&'a Role>> {
    let mut chain = Vec::new();
    let mut seen = BTreeSet::new();
    let mut current = Some(start.to_owned());
    while let Some(name) = current {
        if !seen.insert(name.clone()) || chain.len() >= MAX_ROLE_DEPTH {
            return Err(CoreError::InvalidConfig(format!(
                "role inheritance cycle at `{name}`"
            )));
        }
        let role = roles
            .get(&name)
            .ok_or_else(|| CoreError::InvalidConfig(format!("unknown role `{name}`")))?;
        current = role.parent.clone();
        chain.push(role);
    }
    Ok(chain)
}

pub fn resolve(
    user_roles: &[String],
    user_policies: &[String],
    roles: &BTreeMap<String, Role>,
    policies: &BTreeMap<String, Policy>,
    facts: &RequestFacts,
) -> CoreResult<EffectiveAccess> {
    let mut ids: BTreeSet<String> = user_policies.iter().cloned().collect();
    for r in user_roles {
        for role in role_chain(roles, r)? {
            ids.extend(role.policies.iter().cloned());
        }
    }

    let mut out = EffectiveAccess::default();
    for id in ids {
        let Some(p) = policies.get(&id) else { continue }; // dangling attachment: ignore, never grant
        if !applies(p, facts) {
            continue;
        }
        out.admin_access |= p.admin_access;
        out.panel_access |= p.panel_access || p.admin_access;
        out.rules.extend(p.rules.iter().cloned());
        out.channels.extend(p.channels.iter().cloned());
        out.policy_ids.insert(id);
    }
    Ok(out)
}

fn applies(p: &Policy, f: &RequestFacts) -> bool {
    if p.enforce_2fa && !f.two_factor_passed {
        return false;
    }
    if !p.ip_allowlist.is_empty() {
        let Some(ip) = f.ip.as_deref() else {
            return false;
        };
        if !p.ip_allowlist.iter().any(|allowed| ip_matches(ip, allowed)) {
            return false;
        }
    }
    if let Some((from, to)) = p.active_hours {
        let h = f.utc_hour;
        let inside = if from <= to {
            h >= from && h < to
        } else {
            h >= from || h < to
        };
        if !inside {
            return false;
        }
    }
    true
}

/// Exact match, or prefix match when the entry ends with `.` or `:`.
fn ip_matches(ip: &str, allowed: &str) -> bool {
    if allowed.ends_with('.') || allowed.ends_with(':') {
        ip.starts_with(allowed)
    } else {
        ip == allowed
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn policy(v: serde_json::Value) -> Policy {
        serde_json::from_value(v).unwrap()
    }

    fn setup() -> (BTreeMap<String, Role>, BTreeMap<String, Policy>) {
        let roles = [
            Role {
                name: "staff".into(),
                parent: None,
                policies: vec!["read_products".into()],
            },
            Role {
                name: "manager".into(),
                parent: Some("staff".into()),
                policies: vec!["office_only".into()],
            },
        ]
        .into_iter()
        .map(|r| (r.name.clone(), r))
        .collect();
        let policies = [
            policy(json!({"id": "read_products", "name": "Read products",
                "rules": [{"role": "*", "collection": "products", "action": "read"}]})),
            policy(
                json!({"id": "office_only", "name": "Office", "panel_access": true,
                "ip_allowlist": ["10.0.0."], "enforce_2fa": true}),
            ),
            policy(json!({"id": "night_export", "name": "Night export", "active_hours": [22, 6]})),
        ]
        .into_iter()
        .map(|p| (p.id.clone(), p))
        .collect();
        (roles, policies)
    }

    #[test]
    fn inherits_parent_role_policies() {
        let (roles, policies) = setup();
        let facts = RequestFacts {
            ip: Some("10.0.0.5".into()),
            two_factor_passed: true,
            utc_hour: 12,
        };
        let a = resolve(&["manager".into()], &[], &roles, &policies, &facts).unwrap();
        assert!(a.policy_ids.contains("read_products"));
        assert!(a.panel_access);
    }

    #[test]
    fn guard_rails_drop_policies() {
        let (roles, policies) = setup();
        let outside = RequestFacts {
            ip: Some("8.8.8.8".into()),
            two_factor_passed: true,
            utc_hour: 12,
        };
        let a = resolve(&["manager".into()], &[], &roles, &policies, &outside).unwrap();
        assert!(!a.panel_access, "IP allowlist must block panel access");
        let no_2fa = RequestFacts {
            ip: Some("10.0.0.5".into()),
            two_factor_passed: false,
            utc_hour: 12,
        };
        assert!(
            !resolve(&["manager".into()], &[], &roles, &policies, &no_2fa)
                .unwrap()
                .panel_access
        );
    }

    #[test]
    fn user_policies_and_time_windows() {
        let (roles, policies) = setup();
        let night = RequestFacts {
            utc_hour: 23,
            ..Default::default()
        };
        let day = RequestFacts {
            utc_hour: 12,
            ..Default::default()
        };
        let p = ["night_export".to_owned()];
        assert!(
            resolve(&[], &p, &roles, &policies, &night)
                .unwrap()
                .policy_ids
                .contains("night_export")
        );
        assert!(
            resolve(&[], &p, &roles, &policies, &day)
                .unwrap()
                .policy_ids
                .is_empty()
        );
    }

    #[test]
    fn validates_policies() {
        let ok = policy(
            json!({"id": "editors", "name": "Editors", "ip_allowlist": ["10.0.0.", "2001:db8::1"],
            "rules": [{"collection": "posts", "action": "update", "fields": ["title"], "filter": {"author": {"_eq": "$CURRENT_USER"}}}]}),
        );
        ok.validate().unwrap();
        let bad_ip = policy(json!({"id": "x", "name": "X", "ip_allowlist": ["10.0.0.0/8; drop"]}));
        assert!(bad_ip.validate().is_err());
        let bad_filter = policy(
            json!({"id": "x", "name": "X", "rules": [{"collection": "posts", "action": "read", "filter": {"a": {"_regex": "."}}}]}),
        );
        assert!(bad_filter.validate().is_err());
        let bad_hours = policy(json!({"id": "x", "name": "X", "active_hours": [9, 9]}));
        assert!(bad_hours.validate().is_err());
    }

    #[test]
    fn detects_role_cycles() {
        let mut roles = BTreeMap::new();
        roles.insert(
            "a".into(),
            Role {
                name: "a".into(),
                parent: Some("b".into()),
                policies: vec![],
            },
        );
        roles.insert(
            "b".into(),
            Role {
                name: "b".into(),
                parent: Some("a".into()),
                policies: vec![],
            },
        );
        assert!(role_chain(&roles, "a").is_err());
    }
}
