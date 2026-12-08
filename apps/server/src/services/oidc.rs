//! Use-case: Majan as an OpenID Connect provider for other apps ("sign in
//! with your account"). Rules live in `majan_core::oidc`; this module stores
//! clients, consent requests, codes, access tokens and the signing key.
//!
//! - Off unless the `oidc_provider` security setting is on and `APP_URL` is
//!   set; the issuer is `APP_URL`.
//! - Clients are registered by super admins. A confidential client keeps
//!   only a hash of its secret and must present it; every client must use
//!   PKCE S256.
//! - `authorize` parks the request; the app panel (`/app/oidc`) signs the
//!   person in and asks for consent; the decision returns a single-use code
//!   bound to the client, redirect URI, PKCE challenge, nonce and person.
//! - Access tokens (prefix `mjo_`, hashed) only read `userinfo`, which
//!   re-checks the account on every call. ID tokens are ES256.

use std::collections::HashMap;

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use majan_core::oidc::{self as rules, Person};
use majan_core::ports::{AuditEntry, AuditLog};
use p256::ecdsa::SigningKey;
use p256::ecdsa::signature::Signer;
use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};

use super::challenges;
use super::engine::Engine;
use super::mcp_oauth::OAuthError;
use crate::models::{Admin, User};

const CONSENT: &str = "oidc_consent";
const CODE: &str = "oidc_code";

fn db(e: sqlx::Error) -> laravel::Error {
    crate::http::error::database(e)
}

fn hash(s: &str) -> String {
    hex::encode(Sha256::digest(s.as_bytes()))
}

/// The same length always; compare without an early exit.
fn same(a: &str, b: &str) -> bool {
    a.len() == b.len() && a.bytes().zip(b.bytes()).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

fn now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or_default()
}

/// The issuer, or `None` without `APP_URL`.
pub fn issuer() -> Option<String> {
    super::mcp_oauth::app_url().map(|u| rules::issuer(&u))
}

pub async fn enabled(engine: &Engine) -> laravel::Result<bool> {
    Ok(issuer().is_some() && super::settings::security(engine).await?.oidc_provider)
}

async fn require_enabled(engine: &Engine) -> laravel::Result<String> {
    if !enabled(engine).await? {
        return Err(laravel::abort_with(404, "not found"));
    }
    issuer().ok_or_else(|| laravel::abort_with(404, "not found"))
}

pub async fn discovery(engine: &Engine) -> laravel::Result<Value> {
    Ok(rules::discovery(&require_enabled(engine).await?))
}

async fn audit(engine: &Engine, actor: String, action: &str, ip: Option<String>, payload: Value) {
    let entry = AuditEntry {
        actor,
        action: action.into(),
        collection: "majan_oidc_clients".into(),
        item: None,
        ip,
        payload: Some(payload),
    };
    if let Err(e) = engine.record(entry).await {
        tracing::error!(error = %e, "audit log write failed");
    }
}

// ---- signing key ------------------------------------------------------------------

fn b64(bytes: &[u8]) -> String {
    URL_SAFE_NO_PAD.encode(bytes)
}

fn public_jwk(kid: &str, key: &SigningKey) -> Value {
    let point = key.verifying_key().to_sec1_point(false);
    json!({
        "kty": "EC",
        "crv": "P-256",
        "alg": "ES256",
        "use": "sig",
        "kid": kid,
        "x": b64(point.x().map(|x| x.as_slice()).unwrap_or_default()),
        "y": b64(point.y().map(|y| y.as_slice()).unwrap_or_default()),
    })
}

fn new_key() -> SigningKey {
    use rand::RngCore;
    loop {
        let mut bytes = [0u8; 32];
        rand::rng().fill_bytes(&mut bytes);
        if let Ok(k) = SigningKey::from_slice(&bytes) {
            return k;
        }
    }
}

/// The signing key, made on first use. Two first requests may race: the
/// single `slot` row decides, and both read back the winner. A key that no
/// longer decrypts (restored under another `APP_KEY`) is replaced; clients
/// fetch the new one from the JWKS by its `kid`.
async fn signing_key(engine: &Engine) -> laravel::Result<(String, SigningKey, Value)> {
    for _ in 0..3 {
        let row: Option<(String, String, sqlx::types::Json<Value>)> =
            sqlx::query_as("SELECT kid, private_key, public_jwk FROM majan_oidc_keys WHERE slot = 1")
                .fetch_optional(engine.pool())
                .await
                .map_err(db)?;
        if let Some((kid, private, jwk)) = row {
            let key = laravel::crypt::decrypt_string(&private)
                .ok()
                .and_then(|h| hex::decode(h).ok())
                .and_then(|b| SigningKey::from_slice(&b).ok());
            match key {
                Some(k) => return Ok((kid, k, jwk.0)),
                None => {
                    tracing::warn!(kid, "OIDC signing key does not decrypt with this APP_KEY; replacing it");
                    sqlx::query("DELETE FROM majan_oidc_keys WHERE slot = 1 AND kid = $1")
                        .bind(&kid)
                        .execute(engine.pool())
                        .await
                        .map_err(db)?;
                    continue;
                }
            }
        }
        let key = new_key();
        let kid = challenges::random_secret(8);
        let private = laravel::crypt::encrypt_string(&hex::encode(key.to_bytes()))?;
        sqlx::query(
            "INSERT INTO majan_oidc_keys (slot, kid, private_key, public_jwk) VALUES (1, $1, $2, $3)
             ON CONFLICT (slot) DO NOTHING",
        )
        .bind(&kid)
        .bind(private)
        .bind(sqlx::types::Json(public_jwk(&kid, &key)))
        .execute(engine.pool())
        .await
        .map_err(db)?;
    }
    Err(laravel::Error::msg("could not load the OIDC signing key"))
}

pub async fn jwks(engine: &Engine) -> laravel::Result<Value> {
    require_enabled(engine).await?;
    let (_, _, jwk) = signing_key(engine).await?;
    Ok(json!({ "keys": [jwk] }))
}

/// A compact JWS (ES256) over these claims.
fn sign(kid: &str, key: &SigningKey, claims: &Map<String, Value>) -> String {
    let header = json!({ "alg": "ES256", "typ": "JWT", "kid": kid });
    let input = format!(
        "{}.{}",
        b64(header.to_string().as_bytes()),
        b64(Value::Object(claims.clone()).to_string().as_bytes())
    );
    let sig: p256::ecdsa::Signature = key.sign(input.as_bytes());
    format!("{input}.{}", b64(&sig.to_bytes()))
}

// ---- clients --------------------------------------------------------------------

#[derive(Debug, Clone)]
struct Client {
    client_id: String,
    name: String,
    secret_hash: Option<String>,
    redirect_uris: Vec<String>,
    trusted: bool,
}

type ClientRow = (String, String, Option<String>, Vec<String>, bool);

async fn client(engine: &Engine, client_id: &str) -> laravel::Result<Option<Client>> {
    if client_id.is_empty() || client_id.len() > 64 {
        return Ok(None);
    }
    let row: Option<ClientRow> = sqlx::query_as(
        "SELECT client_id, name, secret_hash, redirect_uris, trusted FROM majan_oidc_clients WHERE client_id = $1",
    )
    .bind(client_id)
    .fetch_optional(engine.pool())
    .await
    .map_err(db)?;
    Ok(
        row.map(|(client_id, name, secret_hash, redirect_uris, trusted)| Client {
            client_id,
            name,
            secret_hash,
            redirect_uris,
            trusted,
        }),
    )
}

/// `GET /admin/oidc/clients`
pub async fn clients(engine: &Engine) -> laravel::Result<Value> {
    let row: (sqlx::types::Json<Value>,) = sqlx::query_as(
        "SELECT COALESCE(json_agg(c ORDER BY c.id), '[]'::json) FROM (
           SELECT c.id, c.client_id, c.name, c.redirect_uris, c.trusted, c.secret_hash IS NOT NULL AS confidential,
                  c.created_at, c.last_used_at
           FROM majan_oidc_clients c) c",
    )
    .fetch_one(engine.pool())
    .await
    .map_err(db)?;
    Ok(row.0.0)
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NewClient {
    name: String,
    redirect_uris: Vec<String>,
    #[serde(default)]
    confidential: bool,
    #[serde(default)]
    trusted: bool,
}

/// Registers a client; the secret (confidential clients) is shown once.
pub async fn create_client(engine: &Engine, admin: &Admin, c: NewClient, ip: Option<String>) -> laravel::Result<Value> {
    rules::check_client(&c.name, &c.redirect_uris).map_err(|m| laravel::abort_with(422, m))?;
    let client_id = format!("mjc_{}", challenges::random_secret(12));
    let secret = c.confidential.then(|| format!("mjs_{}", challenges::random_secret(32)));
    sqlx::query(
        "INSERT INTO majan_oidc_clients (client_id, name, secret_hash, redirect_uris, trusted, created_by)
         VALUES ($1, $2, $3, $4, $5, $6)",
    )
    .bind(&client_id)
    .bind(c.name.trim())
    .bind(secret.as_deref().map(hash))
    .bind(&c.redirect_uris)
    .bind(c.trusted)
    .bind(admin.id)
    .execute(engine.pool())
    .await
    .map_err(db)?;
    audit(
        engine,
        format!("admin:{}", admin.id),
        "oidc_client_create",
        ip,
        json!({ "client_id": client_id, "name": c.name.trim(), "redirect_uris": c.redirect_uris, "trusted": c.trusted }),
    )
    .await;
    Ok(json!({ "client_id": client_id, "client_secret": secret, "issuer": issuer() }))
}

/// Deletes a client; its access tokens go with it.
pub async fn delete_client(engine: &Engine, admin: &Admin, id: i64, ip: Option<String>) -> laravel::Result<()> {
    let gone: Option<String> = sqlx::query_scalar("DELETE FROM majan_oidc_clients WHERE id = $1 RETURNING client_id")
        .bind(id)
        .fetch_optional(engine.pool())
        .await
        .map_err(db)?;
    let client_id = gone.ok_or_else(|| laravel::abort_with(404, "not found"))?;
    audit(
        engine,
        format!("admin:{}", admin.id),
        "oidc_client_delete",
        ip,
        json!({ "client_id": client_id }),
    )
    .await;
    Ok(())
}

// ---- authorization ------------------------------------------------------------------

pub use super::mcp_oauth::Authorize;

fn with_query(uri: &str, pairs: &[(&str, &str)]) -> String {
    match url::Url::parse(uri) {
        Ok(mut u) => {
            {
                let mut q = u.query_pairs_mut();
                for (k, v) in pairs {
                    q.append_pair(k, v);
                }
            }
            u.into()
        }
        Err(_) => uri.to_owned(),
    }
}

fn error_redirect(iss: &str, uri: &str, state: Option<&str>, error: &str, description: &str) -> String {
    let mut pairs = vec![("error", error), ("error_description", description), ("iss", iss)];
    if let Some(s) = state {
        pairs.push(("state", s));
    }
    with_query(uri, &pairs)
}

/// `GET /oidc/authorize`
pub async fn authorize(engine: &Engine, q: &HashMap<String, String>) -> laravel::Result<Authorize> {
    let iss = require_enabled(engine).await?;
    let get = |k: &str| q.get(k).map(String::as_str).filter(|v| !v.is_empty());
    let Some(client) = client(engine, get("client_id").unwrap_or_default()).await? else {
        return Ok(Authorize::Refuse("unknown client".into()));
    };
    let Some(redirect_uri) = get("redirect_uri").filter(|r| rules::redirect_matches(&client.redirect_uris, r)) else {
        return Ok(Authorize::Refuse(
            "the redirect URI is not registered for this client".into(),
        ));
    };
    let state = get("state");
    if state.is_some_and(|s| s.len() > rules::MAX_STATE_LEN) {
        return Ok(Authorize::ClientError(error_redirect(
            &iss,
            redirect_uri,
            None,
            "invalid_request",
            "state is too long",
        )));
    }
    let fail = |error: &str, description: &str| {
        Ok(Authorize::ClientError(error_redirect(
            &iss,
            redirect_uri,
            state,
            error,
            description,
        )))
    };
    if get("request").is_some() {
        return fail("request_not_supported", "request objects are not supported");
    }
    if get("request_uri").is_some() {
        return fail("request_uri_not_supported", "request_uri is not supported");
    }
    if get("response_type") != Some("code") {
        return fail("unsupported_response_type", "only the code flow is supported");
    }
    if get("response_mode").is_some_and(|m| m != "query") {
        return fail("invalid_request", "only response_mode=query is supported");
    }
    let scopes = match rules::requested_scopes(get("scope")) {
        Ok(s) => s,
        Err(m) => return fail("invalid_scope", m),
    };
    if get("code_challenge_method") != Some("S256") || !get("code_challenge").is_some_and(rules::challenge_ok) {
        return fail("invalid_request", "PKCE with S256 is required");
    }
    let nonce = get("nonce");
    if nonce.is_some_and(|n| n.len() > rules::MAX_NONCE_LEN) {
        return fail("invalid_request", "nonce is too long");
    }
    if get("max_age").is_some() {
        return fail("invalid_request", "max_age is not supported");
    }
    let prompt = match rules::prompt(get("prompt")) {
        Ok(p) => p,
        Err(m) => return fail("invalid_request", m),
    };
    if prompt.none {
        // There is no session here to sign in silently with.
        return fail("login_required", "the person must sign in");
    }
    let id = challenges::random_secret(24);
    let payload = json!({
        "client_id": client.client_id,
        "client_name": client.name,
        "trusted": client.trusted && !prompt.consent,
        "login": prompt.login,
        "redirect_uri": redirect_uri,
        "code_challenge": get("code_challenge"),
        "scopes": scopes,
        "state": state,
        "nonce": nonce,
    });
    challenges::put(CONSENT, &id, &payload, rules::CONSENT_TTL_SECS).await?;
    Ok(Authorize::Consent(format!("{iss}/app/oidc?request={id}")))
}

/// What the consent page shows (before sign-in too): which app, where the
/// answer goes and what it learns.
pub async fn consent_info(engine: &Engine, id: &str) -> laravel::Result<Value> {
    require_enabled(engine).await?;
    let p = challenges::peek(CONSENT, id)
        .await?
        .ok_or_else(|| laravel::abort_with(404, "this request expired; start again from the app"))?;
    let redirect = p["redirect_uri"].as_str().unwrap_or_default();
    let host = url::Url::parse(redirect)
        .ok()
        .and_then(|u| u.host_str().map(str::to_owned))
        .unwrap_or_default();
    Ok(json!({
        "client_name": p["client_name"],
        "redirect_host": host,
        "scopes": p["scopes"],
        "trusted": p["trusted"],
        "login": p["login"],
    }))
}

/// The signed-in app user's decision; returns where the browser goes next.
pub async fn decide(
    engine: &Engine,
    user: &User,
    id: &str,
    approve: bool,
    ip: Option<String>,
) -> laravel::Result<String> {
    let iss = require_enabled(engine).await?;
    let p = challenges::take(CONSENT, id)
        .await?
        .ok_or_else(|| laravel::abort_with(404, "this request expired; start again from the app"))?;
    let redirect = p["redirect_uri"].as_str().unwrap_or_default().to_owned();
    let state = p["state"].as_str();
    if !approve {
        return Ok(error_redirect(
            &iss,
            &redirect,
            state,
            "access_denied",
            "the request was denied",
        ));
    }
    let code = challenges::random_secret(32);
    challenges::put(
        CODE,
        &code,
        &json!({
            "client_id": p["client_id"],
            "redirect_uri": redirect,
            "code_challenge": p["code_challenge"],
            "scopes": p["scopes"],
            "nonce": p["nonce"],
            "user_id": user.id,
        }),
        rules::CODE_TTL_SECS,
    )
    .await?;
    audit(
        engine,
        format!("user:{}", user.id),
        "oidc_sign_in",
        ip,
        json!({ "client_id": p["client_id"], "client_name": p["client_name"], "scopes": p["scopes"] }),
    )
    .await;
    let mut pairs = vec![("code", code.as_str()), ("iss", iss.as_str())];
    if let Some(s) = state {
        pairs.push(("state", s));
    }
    Ok(with_query(&redirect, &pairs))
}

// ---- tokens ----------------------------------------------------------------------

type PersonRow = (i64, String, Option<String>, bool, Option<String>);

/// The account behind a code or token, while it may still sign in: active
/// and not waiting for its email confirmation.
async fn person(engine: &Engine, user_id: i64) -> laravel::Result<Option<Person>> {
    let row: Option<PersonRow> = sqlx::query_as(
        "SELECT u.id, u.name, u.email, u.email_verified_at IS NOT NULL, u.phone
         FROM users u
         WHERE u.id = $1 AND u.active AND NOT COALESCE(u.signup_pending, false)",
    )
    .bind(user_id)
    .fetch_optional(engine.pool())
    .await
    .map_err(db)?;
    Ok(row.map(|(id, name, email, email_verified, phone)| Person {
        id,
        name: Some(name),
        email,
        email_verified,
        phone,
    }))
}

fn scopes_of(v: &Value) -> Vec<&'static str> {
    let asked: Vec<&str> = v
        .as_array()
        .map(|a| a.iter().filter_map(Value::as_str).collect())
        .unwrap_or_default();
    rules::SCOPES.iter().copied().filter(|s| asked.contains(s)).collect()
}

/// `POST /oidc/token` (form-encoded). `basic` is the client's HTTP Basic
/// credentials, when sent.
pub async fn token(
    engine: &Engine,
    f: &HashMap<String, String>,
    basic: Option<(String, String)>,
) -> Result<Value, OAuthError> {
    let iss = match require_enabled(engine).await {
        Ok(i) => i,
        Err(_) => return Err(OAuthError::new(404, "invalid_request", "not found")),
    };
    let internal = |e: laravel::Error| {
        tracing::error!(error = %e, "OIDC token request failed");
        OAuthError::new(500, "server_error", "token request failed")
    };
    let get = |k: &str| f.get(k).map(String::as_str).filter(|v| !v.is_empty());
    // Client authentication: Basic, or client_id (+ client_secret) in the form.
    let (client_id, secret) = match (&basic, get("client_id")) {
        (Some((id, _)), Some(form_id)) if id != form_id => {
            return Err(OAuthError::new(400, "invalid_request", "two different client ids"));
        }
        (Some((id, s)), _) => (id.clone(), Some(s.clone())),
        (None, Some(id)) => (id.to_owned(), get("client_secret").map(str::to_owned)),
        (None, None) => {
            return Err(OAuthError::new(
                401,
                "invalid_client",
                "client authentication is required",
            ));
        }
    };
    let Some(client) = client(engine, &client_id).await.map_err(internal)? else {
        return Err(OAuthError::new(401, "invalid_client", "unknown client"));
    };
    if let Some(stored) = &client.secret_hash {
        let sent = secret.as_deref().map(hash).unwrap_or_default();
        if !same(&sent, stored) {
            return Err(OAuthError::new(401, "invalid_client", "wrong or missing client secret"));
        }
    }
    if get("grant_type") != Some("authorization_code") {
        return Err(OAuthError::new(
            400,
            "unsupported_grant_type",
            "only authorization_code is supported",
        ));
    }
    let Some(c) = challenges::take(CODE, get("code").unwrap_or_default())
        .await
        .map_err(internal)?
    else {
        return Err(OAuthError::new(
            400,
            "invalid_grant",
            "the code is invalid, used or expired",
        ));
    };
    if c["client_id"].as_str() != Some(client.client_id.as_str()) || c["redirect_uri"].as_str() != get("redirect_uri") {
        return Err(OAuthError::new(
            400,
            "invalid_grant",
            "the code was issued to another client or redirect URI",
        ));
    }
    if !rules::verifier_matches(
        get("code_verifier").unwrap_or_default(),
        c["code_challenge"].as_str().unwrap_or_default(),
    ) {
        return Err(OAuthError::new(
            400,
            "invalid_grant",
            "the code verifier does not match",
        ));
    }
    let user_id = c["user_id"].as_i64().unwrap_or_default();
    let Some(person) = person(engine, user_id).await.map_err(internal)? else {
        return Err(OAuthError::new(
            400,
            "invalid_grant",
            "the account can no longer sign in",
        ));
    };
    let scopes = scopes_of(&c["scopes"]);
    let access = format!("{}{}", rules::ACCESS_PREFIX, challenges::random_secret(32));
    sqlx::query(
        "INSERT INTO majan_oidc_tokens (token_hash, client_id, user_id, scope, expires_at)
         VALUES ($1, $2, $3, $4, now() + make_interval(secs => $5))",
    )
    .bind(hash(&access))
    .bind(&client.client_id)
    .bind(person.id)
    .bind(scopes.join(" "))
    .bind(rules::ACCESS_TTL_SECS as f64)
    .execute(engine.pool())
    .await
    .map_err(|e| internal(db(e)))?;
    sqlx::query("DELETE FROM majan_oidc_tokens WHERE expires_at < now()")
        .execute(engine.pool())
        .await
        .map_err(|e| internal(db(e)))?;
    sqlx::query("UPDATE majan_oidc_clients SET last_used_at = now() WHERE client_id = $1")
        .bind(&client.client_id)
        .execute(engine.pool())
        .await
        .map_err(|e| internal(db(e)))?;
    let (kid, key, _) = signing_key(engine).await.map_err(internal)?;
    let claims = rules::id_token_claims(&iss, &client.client_id, &person, &scopes, c["nonce"].as_str(), now());
    Ok(json!({
        "access_token": access,
        "token_type": "Bearer",
        "expires_in": rules::ACCESS_TTL_SECS,
        "id_token": sign(&kid, &key, &claims),
        "scope": scopes.join(" "),
    }))
}

/// `GET|POST /oidc/userinfo` with an access token from `token`.
pub async fn userinfo(engine: &Engine, bearer: Option<&str>) -> laravel::Result<Option<Value>> {
    require_enabled(engine).await?;
    let Some(token) = bearer.filter(|t| t.starts_with(rules::ACCESS_PREFIX) && t.len() < 200) else {
        return Ok(None);
    };
    let row: Option<(i64, String)> =
        sqlx::query_as("SELECT user_id, scope FROM majan_oidc_tokens WHERE token_hash = $1 AND expires_at > now()")
            .bind(hash(token))
            .fetch_optional(engine.pool())
            .await
            .map_err(db)?;
    let Some((user_id, scope)) = row else {
        return Ok(None);
    };
    let Some(person) = person(engine, user_id).await? else {
        return Ok(None);
    };
    let scopes: Vec<&str> = rules::SCOPES
        .iter()
        .copied()
        .filter(|s| scope.split(' ').any(|x| x == *s))
        .collect();
    Ok(Some(Value::Object(rules::claims(&person, &scopes))))
}

/// Ends every OIDC access token of an app user (password change, sign-out
/// everywhere).
pub async fn revoke_user(pool: &sqlx::PgPool, user_id: i64) -> laravel::Result<()> {
    sqlx::query("DELETE FROM majan_oidc_tokens WHERE user_id = $1")
        .bind(user_id)
        .execute(pool)
        .await
        .map_err(db)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use jsonwebtoken::{Algorithm, DecodingKey, Validation, decode};

    use super::*;

    #[test]
    fn id_tokens_verify_with_the_published_key() {
        let key = new_key();
        let jwk = public_jwk("k1", &key);
        let person = Person {
            id: 42,
            name: Some("Sara".into()),
            ..Default::default()
        };
        let claims = rules::id_token_claims(
            "https://m.example",
            "c1",
            &person,
            &["openid", "profile"],
            Some("n1"),
            now(),
        );
        let jwt = sign("k1", &key, &claims);
        let dk = DecodingKey::from_ec_components(jwk["x"].as_str().unwrap(), jwk["y"].as_str().unwrap()).unwrap();
        let mut v = Validation::new(Algorithm::ES256);
        v.set_audience(&["c1"]);
        v.set_issuer(&["https://m.example"]);
        let got = decode::<Value>(&jwt, &dk, &v).unwrap();
        assert_eq!(got.header.kid.as_deref(), Some("k1"));
        assert_eq!(got.claims["sub"], "42");
        assert_eq!(got.claims["nonce"], "n1");
        // Another key does not verify it.
        let other = public_jwk("k2", &new_key());
        let dk2 = DecodingKey::from_ec_components(other["x"].as_str().unwrap(), other["y"].as_str().unwrap()).unwrap();
        assert!(decode::<Value>(&jwt, &dk2, &v).is_err());
    }

    #[test]
    fn secrets_compare_fully() {
        assert!(same("abc", "abc"));
        assert!(!same("abc", "abd"));
        assert!(!same("abc", "ab"));
    }
}
