//! Live preview tokens (rules in `majan_core::preview`).
//!
//! A panel admin who can read an item asks for a preview: the server renders
//! the collection's `preview_url` with a fresh token and returns it. The site
//! sends the token back in `X-Majan-Preview` to `GET /api/v1/preview` and
//! gets that one item (or one of its drafts), read as that admin.
//!
//! - Only a hash of the token is stored (`majan_auth_challenges`, kind
//!   `preview`); it lives 30 minutes and can be used many times, since the
//!   frame reloads after every save.
//! - Each use re-checks the admin like a panel session: active account,
//!   same tenant, panel access from policies. Reads go through `DataService`
//!   with the admin's read scope, so a lost grant ends the preview at once.
//! - A token names one item and at most one version: it can read nothing else
//!   and write nothing.

use majan_core::permission::Principal;
use majan_core::query::ReadQuery;
use serde_json::{Value, json};

use super::challenges;
use super::data::DataService;
use super::engine::Engine;
use crate::models::Admin;

const KIND: &str = "preview";
/// Seconds a preview token stays valid.
pub const TTL_SECS: i64 = 30 * 60;

/// What a token carries.
#[derive(serde::Serialize, serde::Deserialize)]
struct Ticket {
    admin: i64,
    tenant: Option<i64>,
    collection: String,
    item: i64,
    version: Option<String>,
    two_factor: bool,
}

/// Issues a token for one item (and draft) and renders the preview URL.
pub async fn issue(
    engine: &Engine,
    admin: &Admin,
    ip: Option<String>,
    collection: &str,
    item: i64,
    version: Option<&str>,
    locale: Option<String>,
) -> laravel::Result<Value> {
    let catalog = super::schema::catalog(engine).await?;
    let Some(template) = catalog.get(collection).and_then(|c| c.meta.preview_url.clone()) else {
        return Err(laravel::abort_with(404, "this collection has no preview URL"));
    };
    let principal = crate::http::handlers::items::admin_principal(admin);
    let data = DataService {
        engine,
        principal,
        ip,
        locale: locale.clone(),
        depth: 0,
    };
    let query = ReadQuery::default();
    // Reading first proves the admin may see the item (and the draft); the
    // values also fill the URL, the draft's values when previewing one.
    let shown = match version {
        Some(key) => data.version(collection, item, key, &query).await?.get("item").cloned(),
        None => data.get(collection, item, &query).await?.get("data").cloned(),
    };
    let shown = shown.and_then(|v| v.as_object().cloned()).unwrap_or_default();
    let token = challenges::random_secret(32);
    let ticket = Ticket {
        admin: admin.id,
        tenant: super::tenancy::current_tenant(),
        collection: collection.to_owned(),
        item,
        version: version.map(str::to_owned),
        two_factor: laravel::context::get_hidden::<bool>("majan.two_factor").unwrap_or(false),
    };
    let payload = serde_json::to_value(&ticket).map_err(|e| laravel::abort_with(500, e.to_string()))?;
    challenges::put(KIND, &token, &payload, TTL_SECS).await?;
    let values = majan_core::preview::Values {
        item: &shown,
        token: &token,
        version,
        locale: locale.as_deref(),
    };
    let url = majan_core::preview::render(&template, &values).map_err(crate::http::error::core)?;
    Ok(json!({
        "url": url,
        "origin": majan_core::preview::origin(&template),
        "expires_in": TTL_SECS,
    }))
}

/// Reads the item a token names, as the admin who asked for the preview.
/// `None` when the token is unknown, expired or its admin lost access.
pub async fn read(
    engine: &Engine,
    token: &str,
    ip: &str,
    query: &ReadQuery,
    locale: Option<String>,
) -> laravel::Result<Option<Value>> {
    let Some(payload) = challenges::peek(KIND, token).await? else {
        return Ok(None);
    };
    let Ok(ticket) = serde_json::from_value::<Ticket>(payload) else {
        return Ok(None);
    };
    let Some(admin) = Admin::find(ticket.admin).await?.filter(|a| a.active) else {
        return Ok(None);
    };
    if admin.tenant_id.is_some() && admin.tenant_id != ticket.tenant {
        return Ok(None);
    }
    if super::tenancy::shared() && ticket.tenant.is_some() && !tenant_active(engine, ticket.tenant).await? {
        return Ok(None);
    }
    super::tenancy::for_grant(ticket.tenant)?;
    laravel::context::add_hidden("majan.two_factor", ticket.two_factor);
    super::observability::set_actor(format!("admin:{}", admin.id));
    let principal: Principal = crate::http::handlers::items::admin_principal(&admin);
    if !super::access::resolve(engine, &principal, Some(ip)).await?.panel {
        return Ok(None);
    }
    let data = DataService {
        engine,
        principal,
        ip: Some(ip.to_owned()),
        locale,
        depth: 0,
    };
    let out = match ticket.version.as_deref() {
        Some(key) => {
            let v = data.version(&ticket.collection, ticket.item, key, query).await?;
            json!({ "data": v.get("item").cloned().unwrap_or(Value::Null), "version": key })
        }
        None => {
            let v = data.get(&ticket.collection, ticket.item, query).await?;
            json!({ "data": v.get("data").cloned().unwrap_or(Value::Null), "version": Value::Null })
        }
    };
    Ok(Some(json!({
        "collection": ticket.collection,
        "id": ticket.item,
        "data": out["data"],
        "version": out["version"],
    })))
}

async fn tenant_active(engine: &Engine, tenant: Option<i64>) -> laravel::Result<bool> {
    let active: Option<bool> = sqlx::query_scalar("SELECT active FROM majan_tenants WHERE id = $1")
        .bind(tenant)
        .fetch_optional(engine.pool())
        .await
        .map_err(crate::http::error::database)?;
    Ok(active.unwrap_or(false))
}
