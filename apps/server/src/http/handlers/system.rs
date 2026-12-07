use laravel::prelude::*;
use serde_json::{Value, json};

use crate::services::engine::Engine;
use crate::services::profile;

/// Public server info used by the panel before login (locales, enabled features).
pub async fn info(engine: Inject<Engine>) -> laravel::Result<Json<Value>> {
    let p = profile::load()?;
    let s = crate::services::settings::effective(&engine).await?;
    let rtl: Vec<&String> = s.locales.iter().filter(|l| majan_core::settings::is_rtl(l)).collect();
    Ok(Json(json!({
        "name": s.project_name,
        "version": env!("CARGO_PKG_VERSION"),
        "locales": s.locales,
        "rtl_locales": rtl,
        "default_locale": s.default_locale,
        "tenancy": p.tenancy,
        "features": p.features,
        "assistant": crate::services::assistant::enabled(),
        "share_links": crate::services::settings::security(&engine).await?.share_links,
        "oidc_provider": crate::services::oidc::enabled(&engine).await?,
        "branding": crate::services::branding::of(&engine, crate::services::tenancy::requested()).await?,
        // The address names the tenant (subdomain or custom domain): sign-in
        // pages then ask for no workspace.
        "tenant_from_address": p.tenant_resolution == majan_core::tenancy::TenantResolution::Subdomain
            && crate::services::tenancy::requested().is_some(),
        "map_tiles": map_tiles(),
        "branch": crate::services::branches::current(),
    })))
}

/// The tile URL template of the panel's map layout: `MAJAN_MAP_TILES`
/// (an https template with `{z}`, `{x}` and `{y}`), else OpenStreetMap.
fn map_tiles() -> String {
    std::env::var("MAJAN_MAP_TILES")
        .ok()
        .filter(|t| majan_core::geo::valid_tiles(t))
        .unwrap_or_else(|| majan_core::geo::DEFAULT_TILES.to_owned())
}

/// `GET /health`: liveness. The process answers; nothing else is checked.
pub async fn health() -> Response {
    Json(json!({ "status": "ok" }))
        .into_response()
        .with_header("cache-control", "no-store")
}

/// `GET /ready`: readiness. The database and Redis answer within a short
/// timeout. The body never says which check failed (see the server log).
pub async fn ready() -> Response {
    let (status, body) = if crate::services::observability::ready().await {
        (StatusCode::OK, "ok")
    } else {
        (StatusCode::SERVICE_UNAVAILABLE, "unavailable")
    };
    (status, Json(json!({ "status": body })))
        .into_response()
        .with_header("cache-control", "no-store")
}

/// `GET /metrics`: Prometheus text. Off (404) unless `MAJAN_METRICS_TOKEN` is
/// set; then the request needs `Authorization: Bearer <token>`.
pub async fn metrics(request: Request) -> laravel::Result<Response> {
    match crate::services::observability::metrics_authorized(request.bearer_token()) {
        None => Err(laravel::abort_with(404, "Not Found")),
        Some(false) => Err(laravel::abort_with(401, "Unauthorized")),
        Some(true) => Ok(crate::services::observability::render()
            .into_response()
            .with_header("content-type", "text/plain; version=0.0.4; charset=utf-8")
            .with_header("cache-control", "no-store")),
    }
}
