//! The install profile: what the user chose when creating the project.
//!
//! Stored in `majan.toml` (written by `majan install` or the web setup wizard)
//! and read once at boot. Every optional module checks the profile, so an
//! unused feature costs nothing and exposes no routes.

use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};

use crate::error::{CoreError, CoreResult};
use crate::tenancy::{TenancyMode, TenantResolution};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Feature {
    /// End-user accounts (register/login) for the application, separate from the panel.
    AppAuth,
    /// File uploads and image transforms.
    Files,
    /// WebSocket subscriptions to collection changes.
    Realtime,
    /// Event-driven automation (on create/update → webhook, email, job).
    Flows,
    /// Dynamic dashboards and widgets in the panel.
    Dashboards,
    /// Activity / audit log of every write.
    Audit,
    /// MCP server so AI agents can work on data under the same permissions.
    Mcp,
}

/// Sign-in with tokens from an existing identity system.
///
/// Exactly one key source: `secret_env` (HS256, the env variable holding a
/// shared secret) or `jwks_url` (RS256/ES256 public keys, fetched and cached).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ExternalJwt {
    /// Required `iss` claim.
    pub issuer: String,
    /// Required `aud` claim, when set.
    #[serde(default)]
    pub audience: Option<String>,
    #[serde(default)]
    pub secret_env: Option<String>,
    #[serde(default)]
    pub jwks_url: Option<String>,
    /// Claim holding the stable user id in the other system.
    #[serde(default = "claim_sub")]
    pub id_claim: String,
    #[serde(default = "claim_email")]
    pub email_claim: String,
    #[serde(default = "claim_name")]
    pub name_claim: String,
    /// Claim carrying the app role; only values in `allowed_roles` are honoured.
    #[serde(default)]
    pub role_claim: Option<String>,
    #[serde(default)]
    pub allowed_roles: Vec<String>,
    #[serde(default = "customer")]
    pub default_role: String,
    /// Create an Majan user on first sight of a new id.
    #[serde(default = "yes")]
    pub auto_create: bool,
    /// Claim holding the tenant slug. Required in multi-tenant installs: a
    /// token is accepted only for the tenant it names.
    #[serde(default)]
    pub tenant_claim: Option<String>,
}

fn claim_sub() -> String {
    "sub".into()
}
fn claim_email() -> String {
    "email".into()
}
fn claim_name() -> String {
    "name".into()
}
fn customer() -> String {
    "customer".into()
}
fn yes() -> bool {
    true
}

impl ExternalJwt {
    pub fn validate(&self) -> CoreResult<()> {
        let bad = |m: &str| Err(CoreError::InvalidConfig(format!("external_jwt: {m}")));
        match (&self.secret_env, &self.jwks_url) {
            (Some(_), Some(_)) | (None, None) => {
                return bad("set exactly one of secret_env or jwks_url");
            }
            (None, Some(url))
                if !url.starts_with("https://")
                    && !url.starts_with("http://localhost")
                    && !url.starts_with("http://host.docker.internal") =>
            {
                return bad("jwks_url must use https");
            }
            _ => {}
        }
        if self.issuer.trim().is_empty() {
            return bad("issuer is required");
        }
        if self.role_claim.is_some() && self.allowed_roles.is_empty() {
            return bad(
                "role_claim needs allowed_roles (roles are never taken blindly from a token)",
            );
        }
        Ok(())
    }

    /// The app role for a token: its role claim if allowed, else the default.
    pub fn role_for(&self, claim: Option<&str>) -> String {
        claim
            .filter(|r| self.allowed_roles.iter().any(|a| a == r))
            .unwrap_or(&self.default_role)
            .to_owned()
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct InstallProfile {
    pub project_name: String,
    #[serde(default)]
    pub tenancy: TenancyMode,
    #[serde(default)]
    pub tenant_resolution: TenantResolution,
    /// Required for subdomain resolution, e.g. "example.com".
    #[serde(default)]
    pub base_domain: Option<String>,
    #[serde(default = "default_locales")]
    pub locales: Vec<String>,
    #[serde(default = "default_locale")]
    pub default_locale: String,
    #[serde(default = "default_features")]
    pub features: BTreeSet<Feature>,
    /// Accept JWTs issued by another system (e.g. your Laravel app) for app users.
    #[serde(default)]
    pub external_jwt: Option<ExternalJwt>,
    /// Sign-in providers for app users (OIDC, GitHub).
    #[serde(default)]
    pub oauth_providers: Vec<crate::oauth::OAuthProvider>,
    /// Passkey sign-in for app users; off when absent.
    #[serde(default)]
    pub passkeys: Option<crate::webauthn::RelyingParty>,
    /// File storage disks and upload rules; two local disks when omitted.
    #[serde(default = "crate::storage::StorageConfig::default_local")]
    pub storage: crate::storage::StorageConfig,
}

fn default_locales() -> Vec<String> {
    vec!["ar".into(), "en".into()]
}
fn default_locale() -> String {
    "ar".into()
}
fn default_features() -> BTreeSet<Feature> {
    [
        Feature::AppAuth,
        Feature::Files,
        Feature::Dashboards,
        Feature::Audit,
    ]
    .into()
}

impl InstallProfile {
    /// Checks cross-field rules after deserialization (from `majan.toml` or the setup wizard).
    pub fn validate(&self) -> CoreResult<()> {
        self.storage.validate()?;
        if let Some(j) = &self.external_jwt {
            j.validate()?;
        }
        crate::oauth::validate_all(&self.oauth_providers)?;
        if let Some(rp) = &self.passkeys {
            rp.validate()?;
        }
        if self.project_name.trim().is_empty() {
            return Err(CoreError::InvalidConfig("project_name is required".into()));
        }
        if !self.locales.contains(&self.default_locale) {
            return Err(CoreError::InvalidConfig(
                "default_locale must be one of locales".into(),
            ));
        }
        if self.tenant_resolution == TenantResolution::Path && self.tenancy != TenancyMode::Single {
            return Err(CoreError::InvalidConfig(
                "tenant_resolution = \"path\" is not available yet; use \"header\" or \"subdomain\"".into(),
            ));
        }
        if self.tenancy != TenancyMode::Single
            && self.tenant_resolution == TenantResolution::Subdomain
            && self.base_domain.is_none()
        {
            return Err(CoreError::InvalidConfig(
                "subdomain tenancy needs base_domain".into(),
            ));
        }
        Ok(())
    }

    pub fn has(&self, f: Feature) -> bool {
        self.features.contains(&f)
    }

    pub fn is_multi_tenant(&self) -> bool {
        self.tenancy != TenancyMode::Single
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn defaults_are_arabic_first_single_tenant() {
        let p: InstallProfile = serde_json::from_value(json!({"project_name": "Shop"})).unwrap();
        assert!(p.validate().is_ok());
        assert_eq!(p.default_locale, "ar");
        assert!(!p.is_multi_tenant());
        assert!(p.has(Feature::Dashboards));
    }

    #[test]
    fn external_jwt_rules() {
        let j = |v: serde_json::Value| serde_json::from_value::<ExternalJwt>(v).unwrap();
        assert!(
            j(json!({"issuer": "https://shop.test", "secret_env": "MAJAN_JWT_SECRET"}))
                .validate()
                .is_ok()
        );
        assert!(
            j(json!({"issuer": "x", "secret_env": "A", "jwks_url": "https://k"}))
                .validate()
                .is_err()
        );
        assert!(
            j(json!({"issuer": "x", "jwks_url": "http://evil.example/jwks"}))
                .validate()
                .is_err()
        );
        assert!(
            j(json!({"issuer": "x", "secret_env": "A", "role_claim": "role"}))
                .validate()
                .is_err()
        );
        let r = j(
            json!({"issuer": "x", "secret_env": "A", "role_claim": "role", "allowed_roles": ["vip"]}),
        );
        assert_eq!(r.role_for(Some("vip")), "vip");
        assert_eq!(
            r.role_for(Some("admin")),
            "customer",
            "unlisted roles fall back to the default"
        );
    }

    #[test]
    fn subdomain_tenancy_requires_base_domain() {
        let p: InstallProfile =
            serde_json::from_value(json!({"project_name": "S", "tenancy": "shared_database"}))
                .unwrap();
        assert!(p.validate().is_err());
    }

    #[test]
    fn unimplemented_tenancy_modes_are_refused() {
        let mut p: InstallProfile =
            serde_json::from_value(json!({"project_name": "Shop"})).unwrap();
        p.tenancy = TenancyMode::SchemaPerTenant;
        p.tenant_resolution = TenantResolution::Header;
        assert!(p.validate().is_ok());
        p.tenancy = TenancyMode::SharedDatabase;
        p.tenant_resolution = TenantResolution::Header;
        assert!(p.validate().is_ok());
        p.tenant_resolution = TenantResolution::Path;
        assert!(p.validate().is_err());
    }
}
