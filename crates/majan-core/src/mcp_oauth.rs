//! OAuth 2.1 for the MCP server (MCP authorization, protocol 2025-11-25):
//! scopes, redirect URIs, client metadata (Client ID Metadata Documents and
//! dynamic registration), PKCE and the resource indicator. Pure rules; the
//! server stores clients, codes and grants.

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use serde_json::Value;
use sha2::{Digest, Sha256};
use url::Url;

pub const SCOPE_READ: &str = "mcp:read";
pub const SCOPE_WRITE: &str = "mcp:write";
pub const SCOPES: [&str; 2] = [SCOPE_READ, SCOPE_WRITE];

pub const MAX_REDIRECT_URIS: usize = 10;
pub const MAX_URI_LEN: usize = 512;
pub const MAX_NAME_LEN: usize = 100;
/// Access tokens are short-lived; refresh tokens rotate on every use.
pub const ACCESS_TTL_SECS: i64 = 3600;
pub const REFRESH_TTL_SECS: i64 = 30 * 24 * 3600;
/// A connection ends this many days after the approval, however often it
/// refreshes; the admin approves again.
pub const MAX_GRANT_DAYS: i32 = 90;
pub const CODE_TTL_SECS: i64 = 120;
/// How long a consent request waits for the person (sign-in included).
pub const CONSENT_TTL_SECS: i64 = 900;

/// The scopes granted: write always includes read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Grant {
    Read,
    Write,
}

impl Grant {
    pub fn scope(self) -> &'static str {
        match self {
            Grant::Read => SCOPE_READ,
            Grant::Write => "mcp:read mcp:write",
        }
    }

    pub fn from_scope(s: &str) -> Grant {
        if s.split(' ').any(|x| x == SCOPE_WRITE) {
            Grant::Write
        } else {
            Grant::Read
        }
    }
}

/// The requested scope: unknown scopes are refused, none means read.
pub fn requested_scope(scope: Option<&str>) -> Result<Grant, String> {
    let mut grant = Grant::Read;
    for s in scope
        .unwrap_or_default()
        .split(' ')
        .filter(|s| !s.is_empty())
    {
        match s {
            SCOPE_READ => {}
            SCOPE_WRITE => grant = Grant::Write,
            other => {
                return Err(format!(
                    "unknown scope `{}`",
                    other.chars().take(40).collect::<String>()
                ));
            }
        }
    }
    Ok(grant)
}

fn is_loopback_host(host: &str) -> bool {
    matches!(host, "localhost" | "127.0.0.1" | "[::1]")
}

/// A redirect URI a client may register: https, or http on the loopback
/// interface (RFC 8252); no fragment, no credentials.
pub fn redirect_uri_ok(uri: &str) -> bool {
    if uri.len() > MAX_URI_LEN || uri.chars().any(|c| c.is_control() || c.is_whitespace()) {
        return false;
    }
    let Ok(u) = Url::parse(uri) else { return false };
    if u.fragment().is_some() || !u.username().is_empty() || u.password().is_some() {
        return false;
    }
    let Some(host) = u.host_str() else {
        return false;
    };
    match u.scheme() {
        "https" => true,
        "http" => is_loopback_host(host),
        _ => false,
    }
}

/// Whether a loopback redirect URI points at this machine only: the consent
/// page warns, since any local program may claim it.
pub fn is_loopback(uri: &str) -> bool {
    Url::parse(uri)
        .ok()
        .and_then(|u| u.host_str().map(is_loopback_host))
        .unwrap_or(false)
}

/// The redirect URI of a request matches a registered one exactly, except
/// that loopback URIs may use any port (RFC 8252 section 7.3).
pub fn redirect_matches(registered: &[String], asked: &str) -> bool {
    if registered.iter().any(|r| r == asked) {
        return true;
    }
    let Ok(a) = Url::parse(asked) else {
        return false;
    };
    if a.scheme() != "http" || !a.host_str().is_some_and(is_loopback_host) {
        return false;
    }
    registered.iter().any(|r| {
        Url::parse(r).is_ok_and(|mut r| {
            let mut a = a.clone();
            r.scheme() == "http" && r.set_port(None).is_ok() && a.set_port(None).is_ok() && r == a
        })
    })
}

/// A client ID that names a Client ID Metadata Document: an https URL with a
/// path, no query, fragment, credentials or dot segments.
pub fn is_metadata_url(client_id: &str) -> bool {
    if client_id.len() > MAX_URI_LEN || !client_id.starts_with("https://") {
        return false;
    }
    let Ok(u) = Url::parse(client_id) else {
        return false;
    };
    let raw_path = &client_id["https://".len()..];
    let path = raw_path.find('/').map(|i| &raw_path[i..]).unwrap_or("");
    u.host_str().is_some()
        && u.query().is_none()
        && u.fragment().is_none()
        && u.username().is_empty()
        && u.password().is_none()
        && path.len() > 1
        && !path.split('/').any(|s| s == "." || s == "..")
        // The parsed URL must be the text itself (no normalisation tricks).
        && u.as_str() == client_id
}

/// What we keep of a client's metadata.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClientMeta {
    pub name: String,
    pub redirect_uris: Vec<String>,
}

/// Checks client metadata, from dynamic registration (`metadata_url` none)
/// or from a Client ID Metadata Document fetched from `metadata_url`. Only
/// public clients with PKCE: no secrets, the code flow only.
pub fn client_meta(doc: &Value, metadata_url: Option<&str>) -> Result<ClientMeta, String> {
    let o = doc
        .as_object()
        .ok_or("client metadata must be a JSON object")?;
    if let Some(url) = metadata_url {
        if o.get("client_id").and_then(Value::as_str) != Some(url) {
            return Err("client_id in the document must equal its URL".into());
        }
    }
    let name = match o.get("client_name") {
        Some(Value::String(s)) => s.trim().to_owned(),
        None | Some(Value::Null) if metadata_url.is_none() => String::new(),
        _ => return Err("client_name must be text".into()),
    };
    if metadata_url.is_some() && name.is_empty() {
        return Err("client_name is required".into());
    }
    if name.chars().count() > MAX_NAME_LEN || name.chars().any(char::is_control) {
        return Err("client_name is too long or has control characters".into());
    }
    let uris = o
        .get("redirect_uris")
        .and_then(Value::as_array)
        .ok_or("redirect_uris is required")?;
    if uris.is_empty() || uris.len() > MAX_REDIRECT_URIS {
        return Err(format!(
            "redirect_uris needs 1 to {MAX_REDIRECT_URIS} entries"
        ));
    }
    let mut redirect_uris = Vec::new();
    for u in uris {
        let s = u.as_str().ok_or("redirect_uris must be text")?;
        if !redirect_uri_ok(s) {
            return Err("redirect URIs must be https, or http on localhost".into());
        }
        if !redirect_uris.iter().any(|x| x == s) {
            redirect_uris.push(s.to_owned());
        }
    }
    match o.get("token_endpoint_auth_method").and_then(Value::as_str) {
        None | Some("none") => {}
        Some(_) => {
            return Err(
                "only public clients (token_endpoint_auth_method `none`) are supported".into(),
            );
        }
    }
    // Other grant and response types a client lists (device code, JWT
    // bearer) are ignored: this server only ever runs the code flow.
    let lists = |key: &str, needed: &str| match o.get(key) {
        None | Some(Value::Null) => true,
        Some(Value::Array(a)) => {
            a.iter().all(Value::is_string) && a.iter().any(|x| x.as_str() == Some(needed))
        }
        _ => false,
    };
    if !lists("grant_types", "authorization_code") {
        return Err("grant_types must include authorization_code".into());
    }
    if !lists("response_types", "code") {
        return Err("response_types must include `code`".into());
    }
    Ok(ClientMeta {
        name,
        redirect_uris,
    })
}

/// A PKCE code challenge (S256 only): 43 base64url characters.
pub fn challenge_ok(challenge: &str) -> bool {
    challenge.len() == 43
        && challenge
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

/// Checks a PKCE verifier against the stored S256 challenge.
pub fn verifier_matches(verifier: &str, challenge: &str) -> bool {
    let ok_chars = verifier
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || b"-._~".contains(&b));
    if !(43..=128).contains(&verifier.len()) || !ok_chars {
        return false;
    }
    let digest = URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()));
    // Same length always; compare without an early exit.
    digest.len() == challenge.len()
        && digest
            .bytes()
            .zip(challenge.bytes())
            .fold(0u8, |acc, (a, b)| acc | (a ^ b))
            == 0
}

/// A resource indicator in canonical form: lower-case scheme and host, no
/// fragment, no trailing slash.
pub fn canonical_resource(s: &str) -> Option<String> {
    let u = Url::parse(s).ok()?;
    if u.fragment().is_some() || !matches!(u.scheme(), "http" | "https") || u.host_str().is_none() {
        return None;
    }
    Some(u.as_str().trim_end_matches('/').to_owned())
}

/// The `resource` a client sent names this MCP server: its URL, or the
/// server's origin. A missing indicator means this server.
pub fn resource_ok(asked: Option<&str>, mcp_url: &str) -> bool {
    let Some(asked) = asked.filter(|a| !a.is_empty()) else {
        return true;
    };
    let (Some(a), Some(m)) = (canonical_resource(asked), canonical_resource(mcp_url)) else {
        return false;
    };
    if a == m {
        return true;
    }
    Url::parse(&m).is_ok_and(|u| a == u.origin().ascii_serialization())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn scopes() {
        assert_eq!(requested_scope(None), Ok(Grant::Read));
        assert_eq!(requested_scope(Some("mcp:read")), Ok(Grant::Read));
        assert_eq!(
            requested_scope(Some("mcp:read mcp:write")),
            Ok(Grant::Write)
        );
        assert_eq!(requested_scope(Some("mcp:write")), Ok(Grant::Write));
        assert!(requested_scope(Some("admin")).is_err());
        assert_eq!(Grant::from_scope(Grant::Write.scope()), Grant::Write);
        assert_eq!(Grant::from_scope("mcp:read"), Grant::Read);
    }

    #[test]
    fn redirect_uris() {
        assert!(redirect_uri_ok("https://claude.ai/api/mcp/auth_callback"));
        assert!(redirect_uri_ok("http://127.0.0.1:33418/callback"));
        assert!(redirect_uri_ok("http://localhost/cb"));
        assert!(redirect_uri_ok("http://[::1]:9000/cb"));
        for bad in [
            "http://example.com/cb",
            "javascript:alert(1)",
            "cursor://anysphere/cb",
            "https://a.com/cb#x",
            "https://u:p@a.com/cb",
            "https://a.com/c b",
            "http://127.0.0.1.evil.com/cb",
            "",
        ] {
            assert!(!redirect_uri_ok(bad), "{bad}");
        }
        let reg = vec![
            "http://127.0.0.1:5000/cb".to_owned(),
            "https://app.example/cb".to_owned(),
        ];
        assert!(redirect_matches(&reg, "http://127.0.0.1:61234/cb"));
        assert!(redirect_matches(&reg, "https://app.example/cb"));
        assert!(!redirect_matches(&reg, "https://app.example/cb2"));
        assert!(!redirect_matches(&reg, "https://app.example:8443/cb"));
        assert!(!redirect_matches(&reg, "http://127.0.0.1:61234/other"));
        assert!(!redirect_matches(&reg, "http://localhost:5000/cb"));
        assert!(is_loopback("http://localhost:1/x") && !is_loopback("https://a.com/x"));
    }

    #[test]
    fn metadata_urls() {
        assert!(is_metadata_url("https://app.example.com/oauth/client.json"));
        for bad in [
            "https://app.example.com",
            "https://app.example.com/",
            "http://app.example.com/c.json",
            "https://app.example.com/c.json?x=1",
            "https://app.example.com/c.json#f",
            "https://u@app.example.com/c.json",
            "https://app.example.com/a/../c.json",
            "https://APP.example.com/c.json",
            "abc",
        ] {
            assert!(!is_metadata_url(bad), "{bad}");
        }
    }

    #[test]
    fn client_metadata() {
        let url = "https://app.example.com/client.json";
        let doc = json!({"client_id": url, "client_name": "App", "redirect_uris": ["https://app.example.com/cb", "https://app.example.com/cb"], "token_endpoint_auth_method": "none", "grant_types": ["authorization_code", "refresh_token"], "response_types": ["code"]});
        assert_eq!(
            client_meta(&doc, Some(url)).unwrap(),
            ClientMeta {
                name: "App".into(),
                redirect_uris: vec!["https://app.example.com/cb".into()]
            }
        );
        assert!(client_meta(&doc, Some("https://other.example/client.json")).is_err());
        let mut no_name = doc.clone();
        no_name.as_object_mut().unwrap().remove("client_name");
        assert!(client_meta(&no_name, Some(url)).is_err());
        assert!(client_meta(&no_name, None).is_ok());
        for patch in [
            json!({"token_endpoint_auth_method": "client_secret_basic"}),
            json!({"grant_types": [1]}),
            json!({"grant_types": ["client_credentials"]}),
            json!({"response_types": ["token"]}),
            json!({"redirect_uris": []}),
            json!({"redirect_uris": ["http://evil.example/cb"]}),
            json!({"redirect_uris": "https://a.com/cb"}),
            json!({"client_name": "x".repeat(101)}),
        ] {
            let mut d = doc.clone();
            for (k, v) in patch.as_object().unwrap() {
                d[k] = v.clone();
            }
            assert!(client_meta(&d, Some(url)).is_err(), "{patch}");
        }
        assert!(client_meta(&json!([]), None).is_err());
        // Published documents list grant types we do not use; they still pass.
        let url = "https://claude.ai/oauth/mcp-oauth-client-metadata";
        let claude = json!({"client_id": url, "client_name": "Claude", "client_uri": "https://claude.ai", "redirect_uris": ["https://claude.ai/api/mcp/auth_callback"], "grant_types": ["authorization_code", "refresh_token", "urn:ietf:params:oauth:grant-type:jwt-bearer"], "response_types": ["code"], "token_endpoint_auth_method": "none"});
        assert!(is_metadata_url(url));
        assert_eq!(client_meta(&claude, Some(url)).unwrap().name, "Claude");
    }

    #[test]
    fn pkce() {
        // RFC 7636 appendix B.
        let verifier = "dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk";
        let challenge = "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM";
        assert!(challenge_ok(challenge));
        assert!(verifier_matches(verifier, challenge));
        assert!(!verifier_matches(
            "dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXl",
            challenge
        ));
        assert!(!verifier_matches("short", challenge));
        assert!(!challenge_ok("plain-challenge"));
    }

    #[test]
    fn resources() {
        let mcp = "https://cms.example.com/api/v1/mcp";
        assert!(resource_ok(None, mcp));
        assert!(resource_ok(Some(mcp), mcp));
        assert!(resource_ok(
            Some("HTTPS://CMS.example.com/api/v1/mcp/"),
            mcp
        ));
        assert!(resource_ok(Some("https://cms.example.com"), mcp));
        assert!(!resource_ok(
            Some("https://other.example.com/api/v1/mcp"),
            mcp
        ));
        assert!(!resource_ok(
            Some("https://cms.example.com/api/v1/items"),
            mcp
        ));
        assert!(!resource_ok(Some("not a url"), mcp));
    }
}
