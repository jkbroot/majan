//! Majan as an OpenID Connect provider: other apps sign their users in with
//! the accounts of this install's app users (authorization code flow with
//! PKCE). Pure rules; the server stores clients, codes, tokens and the
//! signing key.

use serde_json::{Map, Value, json};

use crate::mcp_oauth;

pub const SCOPE_OPENID: &str = "openid";
/// Scopes this provider knows; others in a request are ignored (OIDC Core 3.1.2.1).
pub const SCOPES: [&str; 4] = [SCOPE_OPENID, "profile", "email", "phone"];
pub const CLAIMS: [&str; 6] = [
    "sub",
    "name",
    "email",
    "email_verified",
    "phone_number",
    "phone_number_verified",
];

pub const MAX_REDIRECT_URIS: usize = 10;
pub const MAX_NAME_LEN: usize = 100;
/// The person has this long to sign in and agree.
pub const CONSENT_TTL_SECS: i64 = 900;
pub const CODE_TTL_SECS: i64 = 120;
/// Access tokens only read `userinfo`; ID tokens are for the client at sign-in.
pub const ACCESS_TTL_SECS: i64 = 3600;
pub const ID_TOKEN_TTL_SECS: i64 = 600;
pub const MAX_NONCE_LEN: usize = 255;
pub const MAX_STATE_LEN: usize = 512;

/// Access tokens carry this prefix, so neither API accepts the other's tokens.
pub const ACCESS_PREFIX: &str = "mjo_";

/// The scopes granted for a request: `openid` is required; unknown scopes
/// are dropped; order is fixed and duplicates removed.
pub fn requested_scopes(scope: Option<&str>) -> Result<Vec<&'static str>, &'static str> {
    let asked: Vec<&str> = scope
        .unwrap_or_default()
        .split(' ')
        .filter(|s| !s.is_empty())
        .collect();
    if !asked.contains(&SCOPE_OPENID) {
        return Err("the openid scope is required");
    }
    Ok(SCOPES
        .iter()
        .copied()
        .filter(|s| asked.contains(s))
        .collect())
}

/// A redirect URI a client may register: https, or http on the loopback
/// interface; no fragment or credentials.
pub fn redirect_uri_ok(uri: &str) -> bool {
    mcp_oauth::redirect_uri_ok(uri)
}

/// The request's redirect URI matches a registered one exactly (loopback
/// URIs may change the port).
pub fn redirect_matches(registered: &[String], asked: &str) -> bool {
    mcp_oauth::redirect_matches(registered, asked)
}

pub use mcp_oauth::{challenge_ok, verifier_matches};

/// Checks a new client: a name and 1 to 10 redirect URIs.
pub fn check_client(name: &str, redirect_uris: &[String]) -> Result<(), String> {
    let n = name.trim().chars().count();
    if n == 0 || n > MAX_NAME_LEN {
        return Err(format!("the name needs 1 to {MAX_NAME_LEN} characters"));
    }
    if redirect_uris.is_empty() || redirect_uris.len() > MAX_REDIRECT_URIS {
        return Err(format!("give 1 to {MAX_REDIRECT_URIS} redirect URIs"));
    }
    if let Some(bad) = redirect_uris.iter().find(|u| !redirect_uri_ok(u)) {
        return Err(format!(
            "`{bad}` is not a valid redirect URI (https, or http on localhost; no fragment)"
        ));
    }
    Ok(())
}

/// What is known about the person, for the claims.
#[derive(Debug, Clone, Default)]
pub struct Person {
    pub id: i64,
    pub name: Option<String>,
    pub email: Option<String>,
    pub email_verified: bool,
    pub phone: Option<String>,
}

/// The identity claims for these scopes. `sub` is always there and never
/// changes for an account; an email counts as verified only when the
/// account confirmed it.
pub fn claims(person: &Person, scopes: &[&str]) -> Map<String, Value> {
    let mut m = Map::new();
    m.insert("sub".into(), json!(person.id.to_string()));
    if scopes.contains(&"profile")
        && let Some(n) = person.name.as_deref().filter(|n| !n.is_empty())
    {
        m.insert("name".into(), json!(n));
    }
    if scopes.contains(&"email")
        && let Some(e) = person.email.as_deref().filter(|e| !e.is_empty())
    {
        m.insert("email".into(), json!(e));
        m.insert("email_verified".into(), json!(person.email_verified));
    }
    if scopes.contains(&"phone")
        && let Some(p) = person.phone.as_deref().filter(|p| !p.is_empty())
    {
        m.insert("phone_number".into(), json!(p));
        m.insert("phone_number_verified".into(), json!(false));
    }
    m
}

/// The ID token's claims.
pub fn id_token_claims(
    issuer: &str,
    client_id: &str,
    person: &Person,
    scopes: &[&str],
    nonce: Option<&str>,
    now: i64,
) -> Map<String, Value> {
    let mut m = claims(person, scopes);
    m.insert("iss".into(), json!(issuer));
    m.insert("aud".into(), json!(client_id));
    m.insert("azp".into(), json!(client_id));
    m.insert("iat".into(), json!(now));
    m.insert("exp".into(), json!(now + ID_TOKEN_TTL_SECS));
    if let Some(n) = nonce {
        m.insert("nonce".into(), json!(n));
    }
    m
}

/// The issuer: `APP_URL` without a trailing slash. Discovery, tokens and
/// `iss` on redirects all use exactly this string.
pub fn issuer(app_url: &str) -> String {
    app_url.trim().trim_end_matches('/').to_owned()
}

/// The discovery document (`/.well-known/openid-configuration`).
pub fn discovery(issuer: &str) -> Value {
    let api = format!("{issuer}/api/v1/oidc");
    json!({
        "issuer": issuer,
        "authorization_endpoint": format!("{api}/authorize"),
        "token_endpoint": format!("{api}/token"),
        "userinfo_endpoint": format!("{api}/userinfo"),
        "jwks_uri": format!("{api}/jwks"),
        "response_types_supported": ["code"],
        "response_modes_supported": ["query"],
        "grant_types_supported": ["authorization_code"],
        "subject_types_supported": ["public"],
        "id_token_signing_alg_values_supported": ["ES256"],
        "scopes_supported": SCOPES,
        "claims_supported": CLAIMS,
        "token_endpoint_auth_methods_supported": ["client_secret_basic", "client_secret_post", "none"],
        "code_challenge_methods_supported": ["S256"],
        "authorization_response_iss_parameter_supported": true,
        "prompt_values_supported": ["none", "login", "consent"],
    })
}

/// `prompt`: `none` is refused (no silent sign-in), `login` asks the person
/// to sign in again, `consent` asks even for trusted apps.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Prompt {
    pub none: bool,
    pub login: bool,
    pub consent: bool,
}

pub fn prompt(p: Option<&str>) -> Result<Prompt, &'static str> {
    let mut out = Prompt::default();
    for v in p.unwrap_or_default().split(' ').filter(|s| !s.is_empty()) {
        match v {
            "none" => out.none = true,
            "login" => out.login = true,
            "consent" => out.consent = true,
            "select_account" => {}
            _ => return Err("unknown prompt value"),
        }
    }
    if out.none && (out.login || out.consent) {
        return Err("prompt=none cannot be combined");
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scopes_need_openid() {
        assert_eq!(
            requested_scopes(Some("email openid foo openid")).unwrap(),
            vec!["openid", "email"]
        );
        assert!(requested_scopes(Some("email profile")).is_err());
        assert!(requested_scopes(None).is_err());
    }

    #[test]
    fn claims_follow_scopes() {
        let p = Person {
            id: 7,
            name: Some("Sara".into()),
            email: Some("s@example.test".into()),
            email_verified: false,
            phone: Some("+966500000000".into()),
        };
        let only = claims(&p, &["openid"]);
        assert_eq!(Value::Object(only), json!({"sub": "7"}));
        let all = claims(&p, &["openid", "profile", "email", "phone"]);
        assert_eq!(all["name"], "Sara");
        assert_eq!(all["email_verified"], false);
        assert_eq!(all["phone_number"], "+966500000000");
        let t = id_token_claims("https://m.example", "c1", &p, &["openid"], Some("n"), 100);
        assert_eq!(t["aud"], "c1");
        assert_eq!(t["exp"], 100 + ID_TOKEN_TTL_SECS);
        assert_eq!(t["nonce"], "n");
    }

    #[test]
    fn issuer_has_no_trailing_slash() {
        assert_eq!(issuer("https://m.example.com/ "), "https://m.example.com");
        assert_eq!(
            discovery("https://m.example.com")["jwks_uri"],
            "https://m.example.com/api/v1/oidc/jwks"
        );
    }

    #[test]
    fn prompts() {
        assert!(prompt(Some("none")).unwrap().none);
        assert!(prompt(Some("login consent")).unwrap().login);
        assert!(prompt(Some("none login")).is_err());
        assert!(prompt(Some("bogus")).is_err());
    }

    #[test]
    fn clients_are_checked() {
        assert!(check_client("App", &["https://app.example.com/cb".into()]).is_ok());
        assert!(check_client("App", &["http://localhost:3000/cb".into()]).is_ok());
        assert!(check_client("", &["https://a.example/cb".into()]).is_err());
        assert!(check_client("App", &[]).is_err());
        assert!(check_client("App", &["http://app.example.com/cb".into()]).is_err());
        assert!(check_client("App", &["https://a.example/cb#x".into()]).is_err());
    }
}
