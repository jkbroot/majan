//! Sign-in with OpenID Connect providers (Google, Microsoft, Keycloak, Azure AD,
//! national identity gateways…) and with GitHub (OAuth 2.0 without ID tokens).
//!
//! The flow is built for apps that talk to a stateless API:
//!
//! 1. The app makes a PKCE pair and calls `start` with its `redirect_uri`
//!    (exactly one of the provider's allowlisted URIs) and `code_challenge`.
//!    Majan answers with the provider's authorization URL; the state, nonce and
//!    Majan' own PKCE verifier stay on the server, single-use and short-lived.
//! 2. The provider sends the browser to Majan' callback (built from `APP_URL`,
//!    never from the request). Majan exchanges the code, verifies the ID token
//!    (signature, issuer, audience, nonce, expiry) and finds or creates the
//!    user by (tenant, provider, subject). Emails never link accounts.
//! 3. Majan redirects to the app with a one-time `code` (never a token in a
//!    URL). The app posts it with its `code_verifier` to get a session token,
//!    so an intercepted redirect is useless without the verifier.
//!
//! This module holds the configuration and the pure checks.

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use sha2::{Digest, Sha256};

use crate::error::{CoreError, CoreResult};

/// How long a started sign-in may take at the provider.
pub const STATE_TTL_SECS: i64 = 600;
/// How long the app has to exchange the one-time code.
pub const LOGIN_CODE_TTL_SECS: i64 = 60;
/// Clock skew allowed on `exp` / `iat`.
pub const LEEWAY_SECS: i64 = 60;
/// Longest subject, email or name kept from a provider.
pub const MAX_CLAIM_LEN: usize = 255;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum ProviderKind {
    /// OpenID Connect with discovery at `{issuer}/.well-known/openid-configuration`.
    #[default]
    Oidc,
    /// GitHub's OAuth 2.0 (no ID token; the profile comes from its API).
    Github,
}

/// One sign-in provider, from `[[oauth_providers]]` in `majan.toml`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct OAuthProvider {
    /// Path segment and identity namespace, e.g. `google`. Never change it
    /// once users signed in: identities are stored under it.
    pub id: String,
    /// Button text in apps.
    #[serde(default)]
    pub label: Option<String>,
    #[serde(default)]
    pub kind: ProviderKind,
    /// OIDC issuer (exactly as the provider states it). Unused for GitHub.
    #[serde(default)]
    pub issuer: Option<String>,
    pub client_id: String,
    /// Name of the environment variable holding the client secret.
    pub client_secret_env: String,
    #[serde(default = "default_scopes")]
    pub scopes: Vec<String>,
    /// Where the app may be sent back to, matched exactly.
    pub redirect_uris: Vec<String>,
    /// Create a user on first sign-in.
    #[serde(default = "yes")]
    pub auto_create: bool,
    #[serde(default = "customer")]
    pub default_role: String,
    /// Allows an `http://` issuer. For local development only.
    #[serde(default)]
    pub allow_http: bool,
    /// Also offered on the admin panel's sign-in page. Panel accounts are
    /// never created from it: an identity signs in only once it is linked to
    /// an existing admin.
    #[serde(default)]
    pub panel: bool,
    /// On a first panel sign-in, link the identity to the admin with the same
    /// verified email. Only for a provider whose emails you trust (your own
    /// company's identity provider), never a public one.
    #[serde(default)]
    pub panel_link_email: bool,
}

fn default_scopes() -> Vec<String> {
    vec!["openid".into(), "email".into(), "profile".into()]
}
fn yes() -> bool {
    true
}
fn customer() -> String {
    "customer".into()
}

impl OAuthProvider {
    pub fn validate(&self) -> CoreResult<()> {
        let bad = |m: &str| Err(CoreError::InvalidConfig(format!("oauth provider `{}`: {m}", self.id)));
        crate::ident::Ident::parse(&self.id)?;
        if self.client_id.trim().is_empty() {
            return bad("client_id is required");
        }
        if crate::ident::Ident::parse(&self.client_secret_env.to_ascii_lowercase()).is_err() {
            return bad("client_secret_env must be an environment variable name");
        }
        match (self.kind, &self.issuer) {
            (ProviderKind::Oidc, None) => return bad("issuer is required for oidc"),
            (ProviderKind::Oidc, Some(i)) => {
                let url = url::Url::parse(i).map_err(|_| CoreError::InvalidConfig(format!("oauth provider `{}`: issuer is not a URL", self.id)))?;
                if url.scheme() != "https" && !(self.allow_http && url.scheme() == "http") {
                    return bad("issuer must use https");
                }
                if url.query().is_some() || url.fragment().is_some() {
                    return bad("issuer must not have a query or fragment");
                }
            }
            (ProviderKind::Github, _) => {}
        }
        if self.kind == ProviderKind::Oidc && !self.scopes.iter().any(|s| s == "openid") {
            return bad("scopes must include openid");
        }
        if self.scopes.iter().any(|s| s.is_empty() || s.contains(char::is_whitespace)) {
            return bad("scopes must be single words");
        }
        if self.redirect_uris.is_empty() && !self.panel {
            return bad("list at least one redirect_uris entry (where apps are sent back)");
        }
        if self.panel_link_email && !self.panel {
            return bad("panel_link_email needs panel = true");
        }
        if self.panel_link_email && self.kind == ProviderKind::Github {
            return bad("panel_link_email is for your own OIDC provider, not GitHub");
        }
        for r in &self.redirect_uris {
            let u = url::Url::parse(r).map_err(|_| CoreError::InvalidConfig(format!("oauth provider `{}`: redirect URI `{r}` is not a URL", self.id)))?;
            // Custom schemes (myapp://) are fine for mobile apps; fragments break the query we add.
            if u.fragment().is_some() || u.scheme() == "javascript" || u.scheme() == "data" {
                return bad("redirect URIs cannot have a fragment or a script scheme");
            }
        }
        Ok(())
    }

    /// Offered to apps (it has somewhere to send them back).
    pub fn for_apps(&self) -> bool {
        !self.redirect_uris.is_empty()
    }

    /// The exact-match check for the app's return address.
    pub fn redirect_allowed(&self, uri: &str) -> bool {
        self.redirect_uris.iter().any(|r| r == uri)
    }

    pub fn issuer(&self) -> Option<&str> {
        self.issuer.as_deref()
    }
}

/// Checks the providers list as a whole.
pub fn validate_all(providers: &[OAuthProvider]) -> CoreResult<()> {
    let mut seen = std::collections::BTreeSet::new();
    for p in providers {
        p.validate()?;
        if !seen.insert(p.id.as_str()) {
            return Err(CoreError::InvalidConfig(format!("oauth provider `{}` is listed twice", p.id)));
        }
    }
    Ok(())
}

/// PKCE S256: `base64url(sha256(verifier))`.
pub fn pkce_challenge(verifier: &str) -> String {
    URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()))
}

/// RFC 7636: 43-128 characters from the unreserved set.
pub fn valid_pkce_value(v: &str) -> bool {
    (43..=128).contains(&v.len()) && v.bytes().all(|b| b.is_ascii_alphanumeric() || b"-._~".contains(&b))
}

/// Constant-time check that `verifier` matches the challenge the app sent at start.
pub fn verifier_matches(verifier: &str, challenge: &str) -> bool {
    valid_pkce_value(verifier) && crate::auth::constant_time_eq(pkce_challenge(verifier).as_bytes(), challenge.as_bytes())
}

/// What a sign-in request sends to the provider.
pub struct Authorize<'a> {
    pub endpoint: &'a str,
    pub client_id: &'a str,
    pub callback: &'a str,
    pub scopes: &'a [String],
    pub state: &'a str,
    pub nonce: Option<&'a str>,
    pub challenge: &'a str,
}

/// The provider's authorization URL, keeping any query the endpoint already has.
pub fn authorize_url(a: &Authorize<'_>) -> CoreResult<String> {
    let mut url = url::Url::parse(a.endpoint).map_err(|_| CoreError::InvalidConfig("authorization endpoint is not a URL".into()))?;
    {
        let mut q = url.query_pairs_mut();
        q.append_pair("response_type", "code")
            .append_pair("client_id", a.client_id)
            .append_pair("redirect_uri", a.callback)
            .append_pair("scope", &a.scopes.join(" "))
            .append_pair("state", a.state)
            .append_pair("code_challenge", a.challenge)
            .append_pair("code_challenge_method", "S256");
        if let Some(n) = a.nonce {
            q.append_pair("nonce", n);
        }
    }
    Ok(url.into())
}

/// The app's return address with the result added to its query.
pub fn return_url(redirect_uri: &str, params: &[(&str, &str)]) -> CoreResult<String> {
    let mut url = url::Url::parse(redirect_uri).map_err(|_| CoreError::InvalidConfig("redirect URI is not a URL".into()))?;
    {
        let mut q = url.query_pairs_mut();
        for (k, v) in params {
            q.append_pair(k, v);
        }
    }
    Ok(url.into())
}

/// Who signed in, as the provider vouches for them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Identity {
    pub subject: String,
    /// Only set when the provider marks it verified.
    pub email: Option<String>,
    pub name: Option<String>,
}

fn text(claims: &Map<String, Value>, key: &str) -> Option<String> {
    claims
        .get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty() && s.len() <= MAX_CLAIM_LEN)
        .map(str::to_owned)
}

/// What the ID token must say, besides a valid signature.
pub struct Expected<'a> {
    pub issuer: &'a str,
    pub client_id: &'a str,
    pub nonce: &'a str,
    pub now: i64,
}

/// Checks the claims of a signature-verified ID token (OIDC Core 3.1.3.7).
pub fn check_id_token(claims: &Map<String, Value>, e: &Expected<'_>) -> CoreResult<Identity> {
    let fail = |m: &str| Err(CoreError::Unauthorized(format!("ID token rejected: {m}")));
    if claims.get("iss").and_then(Value::as_str) != Some(e.issuer) {
        return fail("wrong issuer");
    }
    let audiences: Vec<&str> = match claims.get("aud") {
        Some(Value::String(a)) => vec![a.as_str()],
        Some(Value::Array(list)) => list.iter().filter_map(Value::as_str).collect(),
        _ => Vec::new(),
    };
    if !audiences.contains(&e.client_id) {
        return fail("not issued for this client");
    }
    // With several audiences, the authorized party must be this client.
    if audiences.len() > 1 && claims.get("azp").and_then(Value::as_str) != Some(e.client_id) {
        return fail("authorized party is another client");
    }
    match claims.get("exp").and_then(Value::as_i64) {
        Some(exp) if exp + LEEWAY_SECS > e.now => {}
        _ => return fail("expired"),
    }
    if claims.get("iat").and_then(Value::as_i64).is_some_and(|iat| iat > e.now + LEEWAY_SECS) {
        return fail("issued in the future");
    }
    let nonce = claims.get("nonce").and_then(Value::as_str).unwrap_or_default();
    if !crate::auth::constant_time_eq(nonce.as_bytes(), e.nonce.as_bytes()) || e.nonce.is_empty() {
        return fail("nonce does not match");
    }
    let Some(subject) = text(claims, "sub") else { return fail("no subject") };
    let verified = matches!(claims.get("email_verified"), Some(Value::Bool(true)))
        || claims.get("email_verified").and_then(Value::as_str) == Some("true");
    let email = text(claims, "email").filter(|m| verified && m.contains('@')).map(|m| m.to_lowercase());
    let name = text(claims, "name").or_else(|| text(claims, "preferred_username"));
    Ok(Identity { subject, email, name })
}

/// GitHub's `GET /user` profile. Its numeric id is the stable subject (logins can change).
pub fn github_identity(user: &Value) -> CoreResult<Identity> {
    let id = user.get("id").and_then(Value::as_i64).filter(|n| *n > 0);
    let Some(id) = id else { return Err(CoreError::Unauthorized("GitHub profile has no id".into())) };
    let obj = user.as_object().cloned().unwrap_or_default();
    Ok(Identity {
        subject: id.to_string(),
        // GitHub's public email is not a verified-ownership signal; it is kept only as contact data.
        email: None,
        name: text(&obj, "name").or_else(|| text(&obj, "login")),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn provider() -> OAuthProvider {
        serde_json::from_value(json!({
            "id": "keycloak", "issuer": "https://id.example.com/realms/main", "client_id": "majan",
            "client_secret_env": "MAJAN_OAUTH_KEYCLOAK_SECRET", "redirect_uris": ["https://app.example.com/cb", "myapp://auth"]
        }))
        .unwrap()
    }

    #[test]
    fn provider_config_is_checked() {
        assert!(provider().validate().is_ok());
        let mut p = provider();
        p.issuer = Some("http://id.example.com".into());
        assert!(p.validate().is_err(), "http issuer");
        p.allow_http = true;
        assert!(p.validate().is_ok());
        let mut p = provider();
        p.scopes = vec!["email".into()];
        assert!(p.validate().is_err(), "oidc without openid");
        let mut p = provider();
        p.redirect_uris = vec!["https://app.example.com/cb#x".into()];
        assert!(p.validate().is_err());
        let mut p = provider();
        p.client_secret_env = "not a name".into();
        assert!(p.validate().is_err());
        // Panel-only providers need no app redirect; email linking needs the panel.
        let mut p = provider();
        p.redirect_uris.clear();
        assert!(p.validate().is_err(), "no redirect, no panel");
        p.panel = true;
        assert!(p.validate().is_ok() && !p.for_apps());
        p.panel_link_email = true;
        assert!(p.validate().is_ok());
        p.panel = false;
        p.redirect_uris = vec!["https://app.example.com/cb".into()];
        assert!(p.validate().is_err(), "link email without panel");
        let mut p = provider();
        p.kind = ProviderKind::Github;
        p.issuer = None;
        p.scopes = vec!["read:user".into()];
        assert!(p.validate().is_ok());
        assert!(validate_all(&[provider(), provider()]).is_err(), "duplicate ids");
    }

    #[test]
    fn redirects_match_exactly() {
        let p = provider();
        assert!(p.redirect_allowed("https://app.example.com/cb"));
        assert!(p.redirect_allowed("myapp://auth"));
        assert!(!p.redirect_allowed("https://app.example.com/cb/"));
        assert!(!p.redirect_allowed("https://app.example.com/cb?x=1"));
        assert!(!p.redirect_allowed("https://evil.example.com/cb"));
    }

    #[test]
    fn pkce_matches_rfc_7636_example() {
        // RFC 7636, Appendix B.
        let verifier = "dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk";
        assert_eq!(pkce_challenge(verifier), "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM");
        assert!(verifier_matches(verifier, "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM"));
        assert!(!verifier_matches("short", &pkce_challenge("short")));
        assert!(!verifier_matches(&"a".repeat(43), "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM"));
    }

    #[test]
    fn urls_are_built_safely() {
        let scopes = vec!["openid".to_string(), "email".to_string()];
        let u = authorize_url(&Authorize {
            endpoint: "https://id.example.com/auth?prompt=login",
            client_id: "majan",
            callback: "https://api.example.com/api/v1/auth/oauth/keycloak/callback",
            scopes: &scopes,
            state: "s&x=1",
            nonce: Some("n"),
            challenge: "c",
        })
        .unwrap();
        assert!(u.starts_with("https://id.example.com/auth?prompt=login&response_type=code&client_id=majan"), "{u}");
        assert!(u.contains("scope=openid+email") && u.contains("state=s%26x%3D1") && u.contains("code_challenge_method=S256"), "{u}");
        let r = return_url("myapp://auth?from=majan", &[("code", "a b"), ("state", "z")]).unwrap();
        assert_eq!(r, "myapp://auth?from=majan&code=a+b&state=z");
    }

    fn claims(extra: Value) -> Map<String, Value> {
        let mut c = json!({"iss": "https://id.example.com", "aud": "majan", "sub": "u-1", "exp": 2000, "iat": 1000, "nonce": "n1",
            "email": "Sara@Example.com", "email_verified": true, "name": "Sara"})
        .as_object()
        .cloned()
        .unwrap();
        for (k, v) in extra.as_object().unwrap() {
            if v.is_null() {
                c.remove(k);
            } else {
                c.insert(k.clone(), v.clone());
            }
        }
        c
    }

    #[test]
    fn id_token_claims_are_checked() {
        let e = Expected { issuer: "https://id.example.com", client_id: "majan", nonce: "n1", now: 1500 };
        let id = check_id_token(&claims(json!({})), &e).unwrap();
        assert_eq!(id, Identity { subject: "u-1".into(), email: Some("sara@example.com".into()), name: Some("Sara".into()) });
        for (case, extra) in [
            ("issuer", json!({"iss": "https://evil.example.com"})),
            ("audience", json!({"aud": "other"})),
            ("azp", json!({"aud": ["majan", "other"]})),
            ("expired", json!({"exp": 1000})),
            ("future", json!({"iat": 9000})),
            ("nonce", json!({"nonce": "n2"})),
            ("no nonce", json!({"nonce": null})),
            ("no subject", json!({"sub": ""})),
        ] {
            assert!(check_id_token(&claims(extra), &e).is_err(), "{case}");
        }
        assert!(check_id_token(&claims(json!({"aud": ["majan", "other"], "azp": "majan"})), &e).is_ok());
        // Unverified emails are dropped, never used.
        let id = check_id_token(&claims(json!({"email_verified": false})), &e).unwrap();
        assert_eq!(id.email, None);
        let empty = Expected { nonce: "", ..e };
        assert!(check_id_token(&claims(json!({"nonce": ""})), &empty).is_err(), "empty nonce never matches");
    }

    #[test]
    fn github_profiles_use_the_numeric_id() {
        let id = github_identity(&json!({"id": 42, "login": "sara", "name": null, "email": "s@x.io"})).unwrap();
        assert_eq!(id, Identity { subject: "42".into(), email: None, name: Some("sara".into()) });
        assert!(github_identity(&json!({"login": "x"})).is_err());
    }
}
