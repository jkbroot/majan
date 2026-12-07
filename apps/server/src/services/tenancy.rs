//! Tenant scope for `shared_database` installs.
//!
//! A middleware resolves the tenant a request asks for (header or subdomain).
//! Guards then fix the request's scope from the signed-in account:
//! - tenant accounts (app users, tenant admins, tenant API keys) always run in
//!   their own tenant, and are refused on another one;
//! - platform admins (no tenant) run in the requested tenant, or across every
//!   tenant when none is requested.
//!
//! Data is isolated twice: the query layer adds `tenant_id` to every scope
//! (`majan_core::tenancy::scope_for_tenant`), and every data query runs in a
//! transaction that sets the tenant for PostgreSQL Row-Level Security.
//! Without a scope, a shared install sees no rows at all.

use std::collections::HashMap;
use std::sync::{Mutex, RwLock};
use std::time::{Duration, Instant};

use majan_core::tenancy::{TenancyMode, resolve_slug};
use laravel::http::{Next, Request, Response, middleware};
use laravel::prelude::*;
use serde::{Deserialize, Serialize};

use super::engine;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Scope {
    Tenant(i64),
    /// Platform work across tenants (platform admins, cron flows).
    Platform,
}

const REQUESTED: &str = "majan.tenant.requested";
const SCOPE: &str = "majan.tenant.scope";
const CACHE_TTL: Duration = Duration::from_secs(30);

/// True for multi-tenant installs. Both modes share the system tables
/// (users, files, keys, runs) with a `tenant_id` and Row-Level Security.
pub fn shared() -> bool {
    super::profile::load().map(|p| p.is_multi_tenant()).unwrap_or(false)
}

/// True for `schema_per_tenant`: each tenant's collection tables live in its
/// own PostgreSQL schema (and keep `tenant_id` and RLS as further layers).
pub fn per_schema() -> bool {
    super::profile::load().map(|p| p.tenancy == TenancyMode::SchemaPerTenant).unwrap_or(false)
}

pub fn set_scope(scope: Scope) {
    laravel::context::add_hidden(SCOPE, scope);
}

tokio::task_local! {
    /// Scope of a background flow run; per task, so concurrent runs of
    /// different tenants never see each other's scope.
    static RUN_SCOPE: Scope;
}

/// Runs `f` with `scope` (a flow run resumed in the background).
pub async fn with_scope<F: std::future::Future>(scope: Option<Scope>, f: F) -> F::Output {
    match scope {
        Some(s) => RUN_SCOPE.scope(s, f).await,
        None => f.await,
    }
}

pub fn scope() -> Option<Scope> {
    RUN_SCOPE.try_with(|s| *s).ok().or_else(|| laravel::context::get_hidden::<Scope>(SCOPE))
}

/// The tenant id this request is scoped to (`None` for platform or single installs).
pub fn current_tenant() -> Option<i64> {
    match scope() {
        Some(Scope::Tenant(t)) => Some(t),
        _ => None,
    }
}

/// The tenant the request asked for (header or subdomain), already validated.
pub fn requested() -> Option<i64> {
    laravel::context::get_hidden::<i64>(REQUESTED)
}

/// WebSockets: the tenant named in the auth message, already looked up,
/// when the upgrade request named none (browsers cannot send `X-Tenant`).
pub fn set_requested(id: i64) {
    laravel::context::add_hidden(REQUESTED, id);
}

// ---- resolution -----------------------------------------------------------------

/// slug → (active tenant id, looked up at)
type SlugCache = HashMap<String, (Option<i64>, Instant)>;
static CACHE: Mutex<Option<SlugCache>> = Mutex::new(None);

/// Active tenant id for a slug, cached briefly.
pub async fn lookup(slug: &str) -> laravel::Result<Option<i64>> {
    if let Some((id, at)) = CACHE.lock().ok().and_then(|c| c.as_ref().and_then(|m| m.get(slug).copied()))
        && at.elapsed() < CACHE_TTL
    {
        return Ok(id);
    }
    let id: Option<i64> = sqlx::query_scalar("SELECT id FROM majan_tenants WHERE slug = $1 AND active")
        .bind(slug)
        .fetch_optional(engine::shared()?.pool())
        .await
        .map_err(|e| laravel::Error::msg(e.to_string()))?;
    if let Ok(mut c) = CACHE.lock() {
        let map = c.get_or_insert_with(HashMap::new);
        if map.len() > 10_000 {
            map.clear();
        }
        map.insert(slug.to_owned(), (id, Instant::now()));
    }
    Ok(id)
}

/// Forgets cached lookups (after tenants change).
pub fn forget() {
    if let Ok(mut c) = CACHE.lock() {
        *c = None;
    }
    if let Ok(mut d) = DOMAINS.write()
        && let Some(d) = d.as_mut()
    {
        d.1 = None;
    }
}

/// Custom domain → active tenant id, with when it was loaded (`None`: stale).
type DomainMap = (HashMap<String, i64>, Option<Instant>);
static DOMAINS: RwLock<Option<DomainMap>> = RwLock::new(None);

/// The active tenant whose custom domain is `host`. The whole map is cached
/// and reloaded every `CACHE_TTL`, so an unknown host never costs a query;
/// a failed reload keeps the last map.
pub async fn domain_tenant(host: &str) -> Option<i64> {
    if !shared() {
        return None;
    }
    let host = host.to_ascii_lowercase();
    if let Ok(d) = DOMAINS.read()
        && let Some((map, Some(at))) = d.as_ref()
        && at.elapsed() < CACHE_TTL
    {
        return map.get(&host).copied();
    }
    let rows: Result<Vec<(String, i64)>, _> = match engine::shared() {
        Ok(engine) => {
            sqlx::query_as("SELECT domain, id FROM majan_tenants WHERE domain IS NOT NULL AND active")
                .fetch_all(engine.pool())
                .await
        }
        Err(_) => return None,
    };
    let mut d = DOMAINS.write().ok()?;
    match rows {
        Ok(rows) => *d = Some((rows.into_iter().collect(), Some(Instant::now()))),
        Err(e) => {
            tracing::warn!(error = %e, "tenant domains reload failed; keeping the last list");
            if let Some(stale) = d.as_mut() {
                stale.1 = Some(Instant::now());
            }
        }
    }
    d.as_ref().and_then(|(map, _)| map.get(&host).copied())
}

/// Whether Caddy may get a certificate for `host` on demand: an active
/// tenant's custom domain or, with subdomain resolution, an active tenant's
/// `<slug>.<base_domain>`. Anything else is refused, so a stranger's SNI never
/// starts an issuance.
pub async fn tls_allowed(host: &str) -> bool {
    let host = host.trim().trim_end_matches('.').to_ascii_lowercase();
    if host.is_empty() || !shared() {
        return false;
    }
    if domain_tenant(&host).await.is_some() {
        return true;
    }
    let Ok(profile) = super::profile::load() else {
        return false;
    };
    let base = profile.base_domain.clone().unwrap_or_default();
    if base.is_empty() || profile.tenant_resolution != majan_core::tenancy::TenantResolution::Subdomain {
        return false;
    }
    match resolve_slug(profile.tenant_resolution, Some(host.as_str()), None, "/", &base) {
        Some(slug) => matches!(lookup(slug).await, Ok(Some(_))),
        None => false,
    }
}

/// Reads the requested tenant. An unknown or inactive tenant is a 404, so a
/// typo never falls through to platform scope.
#[middleware]
pub async fn resolve_tenant(request: Request, next: Next) -> Response {
    if !shared() {
        return next.run(request).await;
    }
    let Ok(profile) = super::profile::load() else { return next.run(request).await };
    let header = request.header("x-tenant").map(str::to_owned);
    let host = request.host();
    let path = request.uri().path().to_owned();
    let base = profile.base_domain.clone().unwrap_or_default();
    let by_header = profile.tenant_resolution == majan_core::tenancy::TenantResolution::Header;
    let slug = resolve_slug(profile.tenant_resolution, Some(host.as_str()), header.as_deref(), &path, &base).map(str::to_owned);
    // A tenant's own domain, for hosts outside the base domain.
    if slug.is_none()
        && profile.tenant_resolution == majan_core::tenancy::TenantResolution::Subdomain
        && !majan_core::tenancy::is_under(&host, &base)
        && let Some(id) = domain_tenant(&host).await
    {
        laravel::context::add_hidden(REQUESTED, id);
        return next.run(request).await;
    }
    match slug {
        Some(slug) => match lookup(&slug).await {
            Ok(Some(id)) => laravel::context::add_hidden(REQUESTED, id),
            Ok(None) => return laravel::abort_with(404, "unknown tenant").into_response(),
            Err(e) => return e.into_response(),
        },
        // A malformed X-Tenant header is an error, not "no tenant".
        None if by_header && header.is_some() => return laravel::abort_with(400, "invalid tenant").into_response(),
        None => {}
    }
    next.run(request).await
}

// ---- scope per kind of caller --------------------------------------------------------

/// Panel admins: tenant admins stay in their tenant; platform admins use the
/// requested tenant, or every tenant.
pub fn for_admin(admin_tenant: Option<i64>) -> laravel::Result<()> {
    if !shared() {
        return Ok(());
    }
    match (admin_tenant, requested()) {
        (Some(own), Some(asked)) if own != asked => Err(laravel::abort_with(403, "this account belongs to another tenant")),
        (Some(own), _) => {
            set_scope(Scope::Tenant(own));
            Ok(())
        }
        (None, asked) => {
            set_scope(asked.map(Scope::Tenant).unwrap_or(Scope::Platform));
            Ok(())
        }
    }
}

/// An MCP OAuth grant: the tenant (or platform) of the session that
/// consented, whatever the request asks for. A different requested tenant
/// is refused.
pub fn for_grant(grant_tenant: Option<i64>) -> laravel::Result<()> {
    if !shared() {
        return Ok(());
    }
    if requested().is_some_and(|asked| Some(asked) != grant_tenant) {
        return Err(laravel::abort_with(403, "this connection belongs to another tenant"));
    }
    set_scope(grant_tenant.map(Scope::Tenant).unwrap_or(Scope::Platform));
    Ok(())
}

/// App users and anonymous callers: always one tenant, the requested one.
/// A user of another tenant gets `false` (treated as an invalid token).
pub fn for_app(user_tenant: Option<i64>) -> laravel::Result<bool> {
    if !shared() {
        return Ok(true);
    }
    let asked = requested().ok_or_else(|| laravel::abort_with(400, "this request needs a tenant (X-Tenant header)"))?;
    if user_tenant.is_some_and(|t| t != asked) {
        return Ok(false);
    }
    set_scope(Scope::Tenant(asked));
    Ok(true)
}

/// Tenant for app sign-in and sign-up: the requested one in shared installs
/// (required), none in single installs.
pub fn app_tenant() -> laravel::Result<Option<i64>> {
    if !shared() {
        return Ok(None);
    }
    requested().map(Some).ok_or_else(|| laravel::abort_with(400, "this request needs a tenant (X-Tenant header)"))
}

/// Server-to-server API keys: a tenant key stays in its tenant; a platform key
/// uses the requested tenant or every tenant.
pub fn for_api_key(key_tenant: Option<i64>) -> laravel::Result<()> {
    for_admin(key_tenant)
}

/// The tenant to stamp on new rows of system tables (files, users).
pub fn stamp() -> Option<i64> {
    if shared() { current_tenant() } else { None }
}

/// Refuses platform-only actions (data model, flows, policies, tenants) to
/// tenant admins. In single installs every super admin is a platform admin.
pub fn require_platform(super_admin: bool, admin_tenant: Option<i64>) -> laravel::Result<()> {
    if !super_admin || (shared() && admin_tenant.is_some()) {
        return Err(laravel::abort_with(403, "only platform super admins can do this"));
    }
    Ok(())
}
