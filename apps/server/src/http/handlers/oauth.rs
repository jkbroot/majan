//! App sign-in with OIDC providers and GitHub (see `majan_core::oauth`).
//!
//! - `GET  /auth/oauth/providers`             the configured providers
//! - `POST /auth/oauth/{provider}/start`      → `{ url }` to open in a browser
//! - `GET  /auth/oauth/{provider}/callback`   the provider returns here; redirects to the app
//! - `POST /auth/oauth/exchange`              one-time code + PKCE verifier → session token
use laravel::http::Redirect;
use laravel::prelude::*;
use serde::Deserialize;
use serde_json::{Map, Value, json};

use crate::services::{oauth, tenancy};

pub async fn providers() -> laravel::Result<Json<Value>> {
    let list: Vec<Value> = oauth::providers()?
        .iter()
        .filter(|p| p.for_apps())
        .map(|p| json!({ "id": p.id, "label": p.label.clone().unwrap_or_else(|| p.id.clone()), "kind": p.kind }))
        .collect();
    Ok(Json(json!({ "data": list })))
}

#[derive(Deserialize)]
struct StartInput {
    redirect_uri: String,
    code_challenge: String,
    #[serde(default)]
    state: Option<String>,
}

pub async fn start(Params(provider): Params<String>, request: Request) -> laravel::Result<Json<Value>> {
    let raw: Value = request.json()?;
    let input: StartInput = serde_json::from_value(raw).map_err(|e| laravel::abort_with(422, e.to_string()))?;
    let tenant = tenancy::app_tenant()?;
    let url = oauth::start(&provider, &input.redirect_uri, &input.code_challenge, input.state.as_deref(), tenant).await?;
    Ok(Json(json!({ "data": { "url": url } })))
}

#[laravel::query]
pub struct CallbackQuery {
    code: Option<String>,
    state: Option<String>,
    error: Option<String>,
}

pub async fn callback(Params(provider): Params<String>, Query(q): Query<CallbackQuery>) -> laravel::Result<Redirect> {
    let mut query = Map::new();
    for (k, v) in [("code", q.code), ("state", q.state), ("error", q.error)] {
        if let Some(v) = v {
            query.insert(k.into(), Value::String(v));
        }
    }
    Ok(Redirect::to(oauth::callback(&provider, &query).await?))
}

#[derive(Deserialize)]
struct ExchangeInput {
    code: String,
    code_verifier: String,
}

pub async fn exchange(request: Request) -> laravel::Result<Json<Value>> {
    let raw: Value = request.json()?;
    let input: ExchangeInput = serde_json::from_value(raw).map_err(|e| laravel::abort_with(422, e.to_string()))?;
    let user = oauth::exchange(&input.code, &input.code_verifier, tenancy::app_tenant()?).await?;
    super::app_auth::issue_for(&user, &request).await
}
