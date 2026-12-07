//! Use-case: sign-in with OIDC providers and GitHub, for app users and (for
//! providers with `panel = true`) panel admins. The flow and its rules are
//! described in `majan_core::oauth`. Panel admins are never created here: an
//! identity signs in only once it is linked to an existing admin.

use majan_core::oauth::{self as o, Authorize, Expected, Identity, OAuthProvider, ProviderKind};
use jsonwebtoken::{Algorithm, DecodingKey, Validation, decode, decode_header};
use laravel::time::ToSpan;
use serde_json::{Map, Value, json};

use super::challenges;
use super::engine::shared;
use crate::models::{Admin, User};

const STATE: &str = "oauth_state";
const LOGIN: &str = "oauth_login";
const ADMIN_LOGIN: &str = "oauth_admin_login";
/// ID token algorithms accepted (asymmetric only; never `none` or HMAC).
const ID_TOKEN_ALGS: &[Algorithm] =
    &[Algorithm::RS256, Algorithm::RS384, Algorithm::RS512, Algorithm::PS256, Algorithm::ES256, Algorithm::ES384, Algorithm::EdDSA];

fn db(e: sqlx::Error) -> laravel::Error {
    crate::http::error::database(e)
}

fn now() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0)
}

/// The configured providers.
pub fn providers() -> laravel::Result<Vec<OAuthProvider>> {
    Ok(super::profile::load()?.oauth_providers.clone())
}

fn provider(id: &str) -> laravel::Result<OAuthProvider> {
    providers()?.into_iter().find(|p| p.id == id).ok_or_else(|| laravel::abort_with(404, "unknown sign-in provider"))
}

/// The callback address, from `APP_URL` (never from the request's Host).
fn callback_url(id: &str) -> laravel::Result<String> {
    let base = std::env::var("APP_URL").map_err(|_| laravel::Error::msg("APP_URL is not set"))?;
    Ok(format!("{}/api/v1/auth/oauth/{id}/callback", base.trim_end_matches('/')))
}

fn secret(p: &OAuthProvider) -> laravel::Result<String> {
    std::env::var(&p.client_secret_env)
        .ok()
        .filter(|s| !s.is_empty())
        .ok_or_else(|| laravel::Error::msg(format!("{} is not set", p.client_secret_env)))
}

struct Endpoints {
    issuer: Option<String>,
    authorize: String,
    token: String,
    jwks: Option<String>,
}

async fn endpoints(p: &OAuthProvider) -> laravel::Result<Endpoints> {
    if p.kind == ProviderKind::Github {
        return Ok(Endpoints {
            issuer: None,
            authorize: "https://github.com/login/oauth/authorize".into(),
            token: "https://github.com/login/oauth/access_token".into(),
            jwks: None,
        });
    }
    let issuer = p.issuer().unwrap_or_default().trim_end_matches('/').to_owned();
    let cache_key = format!("majan:oidc:discovery:{issuer}");
    let doc: Value = match laravel::cache::get::<Value>(&cache_key).await? {
        Some(v) => v,
        None => {
            let url = format!("{issuer}/.well-known/openid-configuration");
            let res = laravel::http::client::get(url).accept_json().timeout(10.seconds()).await?;
            if !res.status().is_success() {
                return Err(laravel::Error::msg(format!("OIDC discovery failed with {}", res.status())));
            }
            let v: Value = serde_json::from_str(&res.text()).map_err(|e| laravel::Error::msg(format!("OIDC discovery: {e}")))?;
            laravel::cache::put(&cache_key, v.clone(), 60.minutes()).await?;
            v
        }
    };
    let field = |k: &str| doc.get(k).and_then(Value::as_str).map(str::to_owned);
    // The document must be about the configured issuer (OIDC Discovery 4.3).
    let stated = field("issuer").unwrap_or_default();
    if stated != p.issuer().unwrap_or_default() {
        return Err(laravel::Error::msg(format!("OIDC discovery issuer `{stated}` does not match the configured issuer")));
    }
    let need = |k: &str| field(k).ok_or_else(|| laravel::Error::msg(format!("OIDC discovery has no {k}")));
    Ok(Endpoints { issuer: Some(stated), authorize: need("authorization_endpoint")?, token: need("token_endpoint")?, jwks: Some(need("jwks_uri")?) })
}

/// Step 1: the provider URL for an app that wants to sign a user in.
pub async fn start(id: &str, redirect_uri: &str, code_challenge: &str, app_state: Option<&str>, tenant: Option<i64>) -> laravel::Result<String> {
    let p = provider(id)?;
    if !p.redirect_allowed(redirect_uri) {
        return Err(laravel::abort_with(422, "redirect_uri is not one of this provider's redirect_uris"));
    }
    if !o::valid_pkce_value(code_challenge) {
        return Err(laravel::abort_with(422, "code_challenge must be an S256 PKCE challenge (43-128 characters)"));
    }
    if app_state.is_some_and(|s| s.len() > 512) {
        return Err(laravel::abort_with(422, "state is too long"));
    }
    let e = endpoints(&p).await?;
    let state = challenges::random_secret(32);
    let nonce = challenges::random_secret(32);
    let verifier = challenges::random_secret(48);
    let url = o::authorize_url(&Authorize {
        endpoint: &e.authorize,
        client_id: &p.client_id,
        callback: &callback_url(&p.id)?,
        scopes: &p.scopes,
        state: &state,
        nonce: (p.kind == ProviderKind::Oidc).then_some(nonce.as_str()),
        challenge: &o::pkce_challenge(&verifier),
    })
    .map_err(crate::http::error::core)?;
    let payload = json!({
        "provider": p.id, "tenant": tenant, "redirect_uri": redirect_uri, "app_challenge": code_challenge,
        "app_state": app_state, "nonce": nonce, "verifier": verifier,
    });
    challenges::put(STATE, &state, &payload, o::STATE_TTL_SECS).await?;
    Ok(url)
}

/// Step 2: the provider sent the browser back. Returns where to send it next.
pub async fn callback(id: &str, query: &Map<String, Value>) -> laravel::Result<String> {
    let q = |k: &str| query.get(k).and_then(Value::as_str).unwrap_or_default();
    // Without a valid state there is no trusted place to send the browser.
    let Some(saved) = challenges::take(STATE, q("state")).await? else {
        return Err(laravel::abort_with(400, "this sign-in link expired or was already used"));
    };
    let s = |k: &str| saved.get(k).and_then(Value::as_str).unwrap_or_default().to_owned();
    let redirect_uri = s("redirect_uri");
    let app_state = s("app_state");
    let back = |pairs: &[(&str, &str)]| -> laravel::Result<String> {
        let mut all: Vec<(&str, &str)> = pairs.to_vec();
        if !app_state.is_empty() {
            all.push(("state", &app_state));
        }
        o::return_url(&redirect_uri, &all).map_err(crate::http::error::core)
    };
    if s("provider") != id {
        return back(&[("error", "sign_in_failed")]);
    }
    if !q("error").is_empty() {
        return back(&[("error", "access_denied")]);
    }
    if saved.get("panel").and_then(Value::as_bool) == Some(true) {
        let link = saved.get("link_admin").and_then(Value::as_i64);
        let result = async {
            let p = provider(id)?;
            if !p.panel {
                return Err(laravel::abort_with(403, "this provider is not offered on the panel"));
            }
            let identity = identify(&p, q("code"), &s("verifier"), &s("nonce")).await?;
            match link {
                Some(admin_id) => link_identity(&p, &identity, admin_id).await.map(|_| admin_id),
                None => admin_for(&p, &identity).await,
            }
        }
        .await;
        return match result {
            Ok(_) if link.is_some() => back(&[("linked", id)]),
            Ok(admin_id) => {
                let code = challenges::random_secret(32);
                let payload = json!({ "admin": admin_id, "app_challenge": s("app_challenge") });
                challenges::put(ADMIN_LOGIN, &code, &payload, o::LOGIN_CODE_TTL_SECS).await?;
                back(&[("code", &code)])
            }
            Err(e) => {
                tracing::warn!(provider = id, error = %e, "panel sign-in with a provider failed");
                let reason = match e.status().as_u16() {
                    403 => "not_linked",
                    409 => "already_linked",
                    423 => "account_disabled",
                    _ => "sign_in_failed",
                };
                back(&[("error", reason)])
            }
        };
    }
    let tenant = saved.get("tenant").and_then(Value::as_i64);
    let result = async {
        let p = provider(id)?;
        let identity = identify(&p, q("code"), &s("verifier"), &s("nonce")).await?;
        user_for(&p, &identity, tenant).await
    }
    .await;
    match result {
        Ok(user) => {
            let code = challenges::random_secret(32);
            let payload = json!({ "user": user.id, "tenant": tenant, "app_challenge": s("app_challenge") });
            challenges::put(LOGIN, &code, &payload, o::LOGIN_CODE_TTL_SECS).await?;
            back(&[("code", &code)])
        }
        Err(e) => {
            tracing::warn!(provider = id, error = %e, "oauth sign-in failed");
            let reason = if e.status().as_u16() == 403 { "account_disabled" } else { "sign_in_failed" };
            back(&[("error", reason)])
        }
    }
}

/// Exchanges the provider's code and returns who signed in.
async fn identify(p: &OAuthProvider, code: &str, verifier: &str, nonce: &str) -> laravel::Result<Identity> {
    if code.is_empty() || code.len() > 2048 {
        return Err(laravel::abort_with(401, "missing authorization code"));
    }
    let e = endpoints(p).await?;
    let form = [
        ("grant_type", "authorization_code"),
        ("code", code),
        ("redirect_uri", &callback_url(&p.id)?),
        ("client_id", &p.client_id),
        ("client_secret", &secret(p)?),
        ("code_verifier", verifier),
    ];
    let res = laravel::http::client::post(e.token.clone()).accept_json().form(form).timeout(15.seconds()).await?;
    let body: Value = serde_json::from_str(&res.text()).unwrap_or(Value::Null);
    if !res.status().is_success() || body.get("error").is_some() {
        return Err(laravel::abort_with(401, format!("token exchange failed: {}", body.get("error").and_then(Value::as_str).unwrap_or("error"))));
    }
    match p.kind {
        ProviderKind::Oidc => {
            let token = body.get("id_token").and_then(Value::as_str).ok_or_else(|| laravel::abort_with(401, "no ID token"))?;
            let claims = verify_id_token(token, e.jwks.as_deref().unwrap_or_default()).await?;
            let expected = Expected { issuer: e.issuer.as_deref().unwrap_or_default(), client_id: &p.client_id, nonce, now: now() };
            o::check_id_token(&claims, &expected).map_err(crate::http::error::core)
        }
        ProviderKind::Github => {
            let access = body.get("access_token").and_then(Value::as_str).ok_or_else(|| laravel::abort_with(401, "no access token"))?;
            let res = laravel::http::client::get("https://api.github.com/user")
                .accept("application/vnd.github+json")
                .token(access)
                .user_agent("majan")
                .timeout(10.seconds())
                .await?;
            let user: Value = serde_json::from_str(&res.text()).unwrap_or(Value::Null);
            o::github_identity(&user).map_err(crate::http::error::core)
        }
    }
}

/// Verifies the ID token's signature with the provider's keys (one refetch for rotation).
async fn verify_id_token(token: &str, jwks_url: &str) -> laravel::Result<Map<String, Value>> {
    let reject = || laravel::abort_with(401, "ID token signature is not valid");
    let header = decode_header(token).map_err(|_| reject())?;
    if !ID_TOKEN_ALGS.contains(&header.alg) {
        return Err(reject());
    }
    let mut set = super::jwt::jwks(jwks_url, false).await?;
    let pick = |set: &jsonwebtoken::jwk::JwkSet| match &header.kid {
        Some(kid) => set.find(kid).cloned(),
        None if set.keys.len() == 1 => set.keys.first().cloned(),
        None => None,
    };
    let jwk = match pick(&set) {
        Some(k) => k,
        None => {
            set = super::jwt::jwks(jwks_url, true).await?;
            pick(&set).ok_or_else(reject)?
        }
    };
    let key = DecodingKey::from_jwk(&jwk).map_err(|_| reject())?;
    let mut v = Validation::new(header.alg);
    // Issuer, audience, nonce and times are checked by majan_core::oauth.
    v.validate_aud = false;
    v.set_required_spec_claims(&["exp", "iss", "aud", "sub"]);
    v.leeway = o::LEEWAY_SECS as u64;
    decode::<Map<String, Value>>(token, &key, &v).map(|d| d.claims).map_err(|_| reject())
}

/// Finds the user linked to this identity, or creates one.
async fn user_for(p: &OAuthProvider, id: &Identity, tenant: Option<i64>) -> laravel::Result<User> {
    let pool = shared()?.pool();
    let linked: Option<i64> = sqlx::query_scalar(
        "UPDATE majan_user_identities SET last_used_at = now(), updated_at = now()
         WHERE coalesce(tenant_id, 0) = coalesce($1, 0) AND provider = $2 AND subject = $3 RETURNING user_id",
    )
    .bind(tenant)
    .bind(&p.id)
    .bind(&id.subject)
    .fetch_optional(pool)
    .await
    .map_err(db)?;
    let user_id = match linked {
        Some(u) => u,
        None if p.auto_create => create_user(p, id, tenant).await?,
        None => return Err(laravel::abort_with(403, "sign-up with this provider is disabled")),
    };
    let user = User::find(user_id).await?.ok_or_else(|| laravel::abort_with(401, "user not found"))?;
    if !user.active {
        return Err(laravel::abort_with(403, "this account is disabled"));
    }
    Ok(user)
}

async fn create_user(p: &OAuthProvider, id: &Identity, tenant: Option<i64>) -> laravel::Result<i64> {
    let pool = shared()?.pool();
    let mut tx = pool.begin().await.map_err(db)?;
    // The email is kept as contact data when free; it never links to an existing account.
    let email = match &id.email {
        Some(e) => {
            let taken: bool = sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM users WHERE email = $1 AND coalesce(tenant_id, 0) = coalesce($2, 0))")
                .bind(e)
                .bind(tenant)
                .fetch_one(&mut *tx)
                .await
                .map_err(db)?;
            (!taken).then(|| e.clone())
        }
        None => None,
    };
    // A random password: these accounts sign in through the provider.
    let password = laravel::hash::make(&challenges::random_secret(32)).await?.as_str().to_owned();
    let name = id.name.clone().unwrap_or_else(|| format!("{} user", p.label.as_deref().unwrap_or(&p.id)));
    let user_id: i64 = sqlx::query_scalar(
        "INSERT INTO users (name, email, password, role, tenant_id, created_at, updated_at)
         VALUES ($1, $2, $3, $4, $5, now(), now()) RETURNING id",
    )
    .bind(name.chars().take(200).collect::<String>())
    .bind(&email)
    .bind(&password)
    .bind(&p.default_role)
    .bind(tenant)
    .fetch_one(&mut *tx)
    .await
    .map_err(db)?;
    let inserted = sqlx::query(
        "INSERT INTO majan_user_identities (user_id, tenant_id, provider, subject, email, last_used_at)
         VALUES ($1, $2, $3, $4, $5, now()) ON CONFLICT DO NOTHING",
    )
    .bind(user_id)
    .bind(tenant)
    .bind(&p.id)
    .bind(&id.subject)
    .bind(&id.email)
    .execute(&mut *tx)
    .await
    .map_err(db)?
    .rows_affected();
    if inserted == 0 {
        // Another request linked this identity first: use that account.
        tx.rollback().await.map_err(db)?;
        return sqlx::query_scalar(
            "SELECT user_id FROM majan_user_identities WHERE coalesce(tenant_id, 0) = coalesce($1, 0) AND provider = $2 AND subject = $3",
        )
        .bind(tenant)
        .bind(&p.id)
        .bind(&id.subject)
        .fetch_one(pool)
        .await
        .map_err(db);
    }
    tx.commit().await.map_err(db)?;
    Ok(user_id)
}

/// Step 3: the app trades the one-time code (and its PKCE verifier) for the user.
pub async fn exchange(code: &str, verifier: &str, tenant: Option<i64>) -> laravel::Result<User> {
    let invalid = || laravel::abort_with(401, "invalid or expired code");
    let saved = challenges::take(LOGIN, code).await?.ok_or_else(invalid)?;
    let challenge = saved.get("app_challenge").and_then(Value::as_str).unwrap_or_default();
    if !o::verifier_matches(verifier, challenge) {
        return Err(invalid());
    }
    // A code minted in one tenant is not valid in another.
    if saved.get("tenant").and_then(Value::as_i64) != tenant {
        return Err(invalid());
    }
    let user_id = saved.get("user").and_then(Value::as_i64).ok_or_else(invalid)?;
    let user = User::find(user_id).await?.ok_or_else(invalid)?;
    if !user.active {
        return Err(laravel::abort_with(403, "this account is disabled"));
    }
    Ok(user)
}

// ---- panel admins ---------------------------------------------------------------

/// Providers offered on the panel's sign-in page.
pub fn panel_providers() -> laravel::Result<Vec<OAuthProvider>> {
    Ok(providers()?.into_iter().filter(|p| p.panel).collect())
}

fn panel_url(path: &str) -> laravel::Result<String> {
    let base = std::env::var("APP_URL").map_err(|_| laravel::Error::msg("APP_URL is not set"))?;
    Ok(format!("{}{path}", base.trim_end_matches('/')))
}

/// Step 1 for the panel: sign in (`link_admin` none; the panel holds the PKCE
/// verifier for `code_challenge`) or link a provider to the signed-in admin.
pub async fn start_panel(id: &str, code_challenge: &str, link_admin: Option<i64>) -> laravel::Result<String> {
    let p = provider(id)?;
    if !p.panel {
        return Err(laravel::abort_with(404, "unknown sign-in provider"));
    }
    if link_admin.is_none() && !o::valid_pkce_value(code_challenge) {
        return Err(laravel::abort_with(422, "code_challenge must be an S256 PKCE challenge (43-128 characters)"));
    }
    let e = endpoints(&p).await?;
    let state = challenges::random_secret(32);
    let nonce = challenges::random_secret(32);
    let verifier = challenges::random_secret(48);
    let url = o::authorize_url(&Authorize {
        endpoint: &e.authorize,
        client_id: &p.client_id,
        callback: &callback_url(&p.id)?,
        scopes: &p.scopes,
        state: &state,
        nonce: (p.kind == ProviderKind::Oidc).then_some(nonce.as_str()),
        challenge: &o::pkce_challenge(&verifier),
    })
    .map_err(crate::http::error::core)?;
    // The browser comes back to the panel only, never to an address from the request.
    let back = panel_url(if link_admin.is_some() { "/account" } else { "/login/sso" })?;
    let payload = json!({
        "provider": p.id, "panel": true, "link_admin": link_admin, "redirect_uri": back,
        "app_challenge": code_challenge, "nonce": nonce, "verifier": verifier,
    });
    challenges::put(STATE, &state, &payload, o::STATE_TTL_SECS).await?;
    Ok(url)
}

/// The admin linked to this identity; on a first sign-in, the admin with
/// the same verified email when the provider allows it.
async fn admin_for(p: &OAuthProvider, id: &Identity) -> laravel::Result<i64> {
    let pool = shared()?.pool();
    let linked: Option<i64> = sqlx::query_scalar(
        "UPDATE majan_admin_identities SET last_used_at = now() WHERE provider = $1 AND subject = $2 RETURNING admin_id",
    )
    .bind(&p.id)
    .bind(&id.subject)
    .fetch_optional(pool)
    .await
    .map_err(db)?;
    let admin_id = match (linked, &id.email) {
        (Some(a), _) => a,
        (None, Some(email)) if p.panel_link_email => {
            let found: Option<i64> = sqlx::query_scalar("SELECT id FROM majan_admins WHERE lower(email) = lower($1) AND active")
                .bind(email)
                .fetch_optional(pool)
                .await
                .map_err(db)?;
            let a = found.ok_or_else(|| laravel::abort_with(403, "no panel account has this email"))?;
            link_identity(p, id, a).await?;
            a
        }
        _ => return Err(laravel::abort_with(403, "this sign-in is not linked to a panel account")),
    };
    let admin = Admin::find(admin_id).await?.ok_or_else(|| laravel::abort_with(403, "not linked"))?;
    if !admin.active {
        return Err(laravel::abort_with(423, "this account is disabled"));
    }
    Ok(admin_id)
}

/// Links an identity to an admin; an identity linked to someone else stays theirs.
async fn link_identity(p: &OAuthProvider, id: &Identity, admin_id: i64) -> laravel::Result<()> {
    let owner: i64 = sqlx::query_scalar(
        "WITH ins AS (
             INSERT INTO majan_admin_identities (admin_id, provider, subject, email, last_used_at)
             VALUES ($1, $2, $3, $4, now()) ON CONFLICT (provider, subject) DO NOTHING RETURNING admin_id)
         SELECT admin_id FROM ins UNION ALL
         SELECT admin_id FROM majan_admin_identities WHERE provider = $2 AND subject = $3 LIMIT 1",
    )
    .bind(admin_id)
    .bind(&p.id)
    .bind(&id.subject)
    .bind(&id.email)
    .fetch_one(shared()?.pool())
    .await
    .map_err(db)?;
    if owner != admin_id {
        return Err(laravel::abort_with(409, "this identity is linked to another account"));
    }
    Ok(())
}

/// Step 3 for the panel: the one-time code and the panel's PKCE verifier
/// give the admin; the caller then signs them in like a password sign-in.
pub async fn exchange_panel(code: &str, verifier: &str) -> laravel::Result<Admin> {
    let invalid = || laravel::abort_with(401, "invalid or expired code");
    let saved = challenges::take(ADMIN_LOGIN, code).await?.ok_or_else(invalid)?;
    let challenge = saved.get("app_challenge").and_then(Value::as_str).unwrap_or_default();
    if !o::verifier_matches(verifier, challenge) {
        return Err(invalid());
    }
    let id = saved.get("admin").and_then(Value::as_i64).ok_or_else(invalid)?;
    Admin::find(id).await?.filter(|a| a.active).ok_or_else(invalid)
}

/// The signed-in admin's linked identities.
pub async fn identities(admin_id: i64) -> laravel::Result<Value> {
    let data: sqlx::types::Json<Value> = sqlx::query_scalar(
        "SELECT COALESCE(json_agg(t), '[]'::json) FROM (
           SELECT id, provider, email, created_at, last_used_at FROM majan_admin_identities
           WHERE admin_id = $1 ORDER BY id) t",
    )
    .bind(admin_id)
    .fetch_one(shared()?.pool())
    .await
    .map_err(db)?;
    Ok(data.0)
}

pub async fn unlink(admin_id: i64, id: i64) -> laravel::Result<()> {
    let n = sqlx::query("DELETE FROM majan_admin_identities WHERE id = $1 AND admin_id = $2")
        .bind(id)
        .bind(admin_id)
        .execute(shared()?.pool())
        .await
        .map_err(db)?
        .rows_affected();
    if n == 0 {
        return Err(laravel::abort_with(404, "not found"));
    }
    Ok(())
}
