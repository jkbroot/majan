//! Custom API endpoints defined in the panel, served under `/api/v1/x/...`.
//!
//! Routing, the input contract and validation live in `majan_core::endpoint`
//! (pure, tested). This module authenticates the caller, applies rate limits
//! and caching, and runs the handler (a flow, a query or an aggregate).

use majan_core::dashboard::WidgetQuery;
use majan_core::endpoint::{Endpoint, EndpointAuth, EndpointRouter, Handler, Method};
use majan_core::flow;
use majan_core::permission::Principal;
use majan_core::ports::SchemaRepository;
use majan_core::query::ReadQuery;
use laravel::prelude::*;
use laravel::rate_limit::{self, Limit};
use laravel::time::ToSpan;
use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};
use sqlx::Row;

use super::data::DataService;
use super::engine::Engine;
use crate::http::error;

fn db(e: sqlx::Error) -> laravel::Error {
    laravel::Error::msg(e.to_string())
}

pub async fn load_all(engine: &Engine) -> laravel::Result<Vec<Endpoint>> {
    let rows: Vec<sqlx::types::Json<Endpoint>> =
        sqlx::query_scalar("SELECT definition FROM majan_endpoints ORDER BY key").fetch_all(engine.pool()).await.map_err(db)?;
    Ok(rows.into_iter().map(|j| j.0).collect())
}

/// A caller resolved from the request: who they are and a stable key for limits and caching.
struct Caller {
    principal: Principal,
    key: String,
}

/// `X-Api-Key` → the key's policy as a service principal.
async fn api_key_principal(engine: &Engine, key: &str) -> laravel::Result<Option<Principal>> {
    Ok(key_principal(engine, key, false).await?.map(|(p, _)| p))
}

/// An API key allowed on the MCP server, as a service principal (also sets
/// the key's tenant scope).
/// The key's principal and whether it is read-only on MCP.
pub async fn mcp_principal(engine: &Engine, key: &str) -> laravel::Result<Option<(Principal, bool)>> {
    key_principal(engine, key, true).await
}

async fn key_principal(engine: &Engine, key: &str, mcp: bool) -> laravel::Result<Option<(Principal, bool)>> {
    if key.is_empty() || key.len() > 200 {
        return Ok(None);
    }
    let hash = hex::encode(Sha256::digest(key.as_bytes()));
    let row = sqlx::query(
        "UPDATE majan_api_keys SET last_used_at = now() WHERE key_hash = $1 AND active
           AND (expires_at IS NULL OR expires_at > now()) AND (mcp OR NOT $2) RETURNING id, policy_key, tenant_id, mcp_read_only",
    )
    .bind(&hash)
    .bind(mcp)
    .fetch_optional(engine.pool())
    .await
    .map_err(db)?;
    Ok(match row {
        Some(r) => {
            super::tenancy::for_api_key(r.try_get("tenant_id").map_err(db)?)?;
            let id: i64 = r.try_get("id").map_err(db)?;
            super::observability::set_actor(format!("key:{id}"));
            Some((Principal::Service { policy: r.try_get("policy_key").map_err(db)? }, r.try_get("mcp_read_only").map_err(db)?))
        }
        None => None,
    })
}

async fn caller(engine: &Engine, auth: &EndpointAuth, request: &Request) -> laravel::Result<Caller> {
    use laravel::auth::RequestGuard;
    let ip = request.ip().to_string();
    let bearer = request.bearer_token().is_some();
    let app_user = || async {
        match crate::http::guards::AppTokens.user(request).await? {
            Some(u) => Ok(Some(Caller { key: format!("user:{}", u.id), principal: crate::http::handlers::items::user_principal(&u) })),
            None => Ok::<_, laravel::Error>(None),
        }
    };
    let admin = || async {
        match crate::http::guards::AdminTokens.user(request).await? {
            Some(a) => Ok(Some(Caller { key: format!("admin:{}", a.id), principal: crate::http::handlers::items::admin_principal(&a) })),
            None => Ok::<_, laravel::Error>(None),
        }
    };
    let unauthorized = || laravel::abort_with(401, "authentication required");
    match auth {
        EndpointAuth::Public => {
            super::tenancy::for_app(None)?;
            Ok(Caller { principal: Principal::Public, key: format!("ip:{ip}") })
        }
        EndpointAuth::AppUser => app_user().await?.ok_or_else(unauthorized),
        EndpointAuth::Admin => admin().await?.ok_or_else(unauthorized),
        EndpointAuth::ApiKey => {
            let key = request.header("x-api-key").ok_or_else(unauthorized)?.to_owned();
            let principal = api_key_principal(engine, &key).await?.ok_or_else(unauthorized)?;
            Ok(Caller { principal, key: format!("key:{}", &hex::encode(Sha256::digest(key.as_bytes()))[..16]) })
        }
        EndpointAuth::Policies { any_of } => {
            let c = if bearer {
                match app_user().await? {
                    Some(c) => c,
                    None => admin().await?.ok_or_else(unauthorized)?,
                }
            } else {
                return Err(unauthorized());
            };
            let access = super::access::resolve(engine, &c.principal, Some(&ip)).await?;
            let super_admin = matches!(c.principal, Principal::Admin { super_admin: true, .. });
            if !super_admin && !any_of.iter().any(|p| access.policies.contains(p)) {
                return Err(laravel::abort_with(403, "forbidden"));
            }
            Ok(c)
        }
    }
}

fn method_of(request: &Request) -> laravel::Result<Method> {
    Ok(match request.method().as_str() {
        "GET" => Method::Get,
        "POST" => Method::Post,
        "PUT" => Method::Put,
        "PATCH" => Method::Patch,
        "DELETE" => Method::Delete,
        _ => return Err(laravel::abort_with(405, "method not allowed")),
    })
}

/// Cache key of an endpoint answer: caller, tenant, endpoint and input.
fn cache_key(caller: &str, tenant: Option<i64>, endpoint: &str, input: &Map<String, Value>) -> String {
    let tenant = tenant.map_or_else(|| "-".to_owned(), |t| t.to_string());
    let digest = hex::encode(Sha256::digest(
        format!("{caller}|{tenant}|{endpoint}|{}", Value::Object(input.clone())).as_bytes(),
    ));
    format!("endpoint:{endpoint}:{}", &digest[..24])
}

/// Serves `/api/v1/x/{*path}`.
pub async fn dispatch(engine: &Engine, path: &str, request: &Request) -> laravel::Result<Response> {
    let method = method_of(request)?;
    let all = load_all(engine).await?;
    let router = EndpointRouter::build(all).map_err(error::core)?;
    let (endpoint, params) = router.find(method, &format!("/{path}")).ok_or_else(|| laravel::abort_with(404, "not found"))?;
    let endpoint = endpoint.clone();
    let caller = caller(engine, &endpoint.auth, request).await?;

    if let Some(rl) = &endpoint.rate_limit {
        let who = match rl.by.as_str() {
            "ip" => format!("ip:{}", request.ip()),
            _ => caller.key.clone(),
        };
        rate_limit::attempt(&format!("endpoint:{}:{who}", endpoint.id), Limit::per_minute(rl.per_minute.max(1))).await??;
    }

    // Input = query string + route params + JSON body; unknown keys are dropped by the contract.
    let mut raw: Map<String, Value> = url::form_urlencoded::parse(request.uri().query().unwrap_or("").as_bytes())
        .map(|(k, v)| (k.into_owned(), Value::String(v.into_owned())))
        .collect();
    raw.extend(params);
    if method != Method::Get
        && let Ok(Value::Object(body)) = request.json::<Value>()
    {
        raw.extend(body);
    }
    let country = crate::http::handlers::users::default_country().await?;
    let input = endpoint.validate_input(&raw, &country).map_err(error::core)?;

    // The tenant is part of the key: a public caller has the same key in every
    // tenant, and one tenant's answer must never be served to another.
    let tenant = crate::services::tenancy::current_tenant().or_else(crate::services::tenancy::requested);
    let cache_key = endpoint.cache_seconds.map(|_| cache_key(&caller.key, tenant, &endpoint.id, &input));
    if let Some(key) = &cache_key
        && let Some(hit) = laravel::cache::get::<Value>(key).await?
    {
        return Ok(Json(hit).into_response().with_header("x-cache", "hit"));
    }

    let output = run_handler(engine, &endpoint, &input, caller.principal.clone()).await?;
    let ctx = json!({ "$input": input, "$output": output });
    let body = match &endpoint.response {
        Some(template) => flow::render(template, &ctx),
        None => json!({ "data": output }),
    };
    if let (Some(key), Some(secs)) = (&cache_key, endpoint.cache_seconds) {
        laravel::cache::put(key, body.clone(), (secs as i64).seconds()).await?;
    }
    Ok(Json(body).into_response().with_header("x-cache", if cache_key.is_some() { "miss" } else { "off" }))
}

async fn run_handler(engine: &Engine, endpoint: &Endpoint, input: &Map<String, Value>, principal: Principal) -> laravel::Result<Value> {
    let ctx = json!({ "$input": input });
    match &endpoint.handler {
        Handler::Flow { flow } => {
            let trigger = json!({ "type": "endpoint", "endpoint": endpoint.id, "input": input });
            super::flows::run_inline(engine, flow, None, trigger, principal, 0).await
        }
        Handler::Query { collection, query } => {
            let rendered = flow::render(query, &ctx);
            let q: ReadQuery = serde_json::from_value(if rendered.is_null() { json!({}) } else { rendered })
                .map_err(|e| laravel::abort_with(500, format!("endpoint query: {e}")))?;
            let svc = DataService { engine, principal, ip: None, locale: input.get("locale").and_then(Value::as_str).map(str::to_owned), depth: 0 };
            let out = svc.list(collection, &q).await?;
            Ok(json!({ "items": out["data"], "total": out["meta"]["total"] }))
        }
        Handler::Aggregate { query } => {
            let q: WidgetQuery = serde_json::from_value(flow::render(query, &ctx)).map_err(|e| laravel::abort_with(500, format!("endpoint aggregate: {e}")))?;
            let svc = DataService { engine, principal, ip: None, locale: None, depth: 0 };
            svc.aggregate(&q).await
        }
        Handler::Rust { name } => super::extensions::call(name, input, &principal).await,
        Handler::Plugin { plugin, operation } => super::plugins::run(engine, plugin, operation, &Value::Object(input.clone())).await,
    }
}

/// Validates and stores an endpoint under `key`.
pub async fn save(engine: &Engine, key: &str, mut raw: Value) -> laravel::Result<Endpoint> {
    majan_core::ident::Ident::parse(key).map_err(error::core)?;
    raw["id"] = Value::String(key.to_owned());
    let endpoint: Endpoint = serde_json::from_value(raw).map_err(|e| laravel::abort_with(422, e.to_string()))?;
    validate(engine, &endpoint).await?;
    sqlx::query(
        "INSERT INTO majan_endpoints (key, definition, created_at, updated_at) VALUES ($1, $2, now(), now())
         ON CONFLICT (key) DO UPDATE SET definition = $2, version = majan_endpoints.version + 1, updated_at = now()",
    )
    .bind(key)
    .bind(sqlx::types::Json(&endpoint))
    .execute(engine.pool())
    .await
    .map_err(db)?;
    Ok(endpoint)
}

/// Checks an endpoint before saving: shape, route conflicts and references.
pub async fn validate(engine: &Engine, endpoint: &Endpoint) -> laravel::Result<()> {
    endpoint.validate().map_err(error::core)?;
    let mut all: Vec<Endpoint> = load_all(engine).await?.into_iter().filter(|e| e.id != endpoint.id).collect();
    all.push(endpoint.clone());
    EndpointRouter::build(all).map_err(error::core)?;
    match &endpoint.handler {
        Handler::Flow { flow } if super::flows::load_owned(engine, flow, None).await?.is_none() => Err(laravel::abort_with(422, format!("unknown flow `{flow}`"))),
        Handler::Query { collection, .. } if engine.find(collection).await.map_err(error::port)?.is_none() => {
            Err(laravel::abort_with(422, format!("unknown collection `{collection}`")))
        }
        Handler::Rust { name } if !super::extensions::exists(name) => Err(laravel::abort_with(422, format!("no Rust extension named `{name}`"))),
        Handler::Plugin { plugin, operation } => super::plugins::require_operation(engine, plugin, operation).await,
        _ => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cache_key_separates_tenants() {
        let input = Map::from_iter([("limit".to_owned(), json!(20))]);
        let a = cache_key("public", Some(1), "store_catalog", &input);
        assert_eq!(a, cache_key("public", Some(1), "store_catalog", &input));
        assert_ne!(a, cache_key("public", Some(2), "store_catalog", &input));
        assert_ne!(a, cache_key("public", None, "store_catalog", &input));
        assert_ne!(a, cache_key("user:1", Some(1), "store_catalog", &input));
        assert!(a.starts_with("endpoint:store_catalog:"));
    }
}
