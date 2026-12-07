//! Dynamic dashboards: run a widget query and store dashboard layouts.
use majan_core::dashboard::{self, WidgetQuery};
use laravel::prelude::*;
use serde_json::{Value, json};

use crate::http::error;
use crate::http::handlers::items::admin_principal;
use crate::models::Admin;
use crate::services::data::DataService;
use crate::services::engine::Engine;

/// `POST /admin/insights/query` with a WidgetQuery body → `[{label, value}]`.
/// Compiled with the admin's own permissions, like any other read.
pub async fn query(
    Authenticated(admin): Authenticated<Admin>,
    engine: Inject<Engine>,
    request: Request,
) -> laravel::Result<Json<Value>> {
    let ip = Some(request.ip().to_string());
    let raw: Value = request.json()?;
    let q: WidgetQuery = serde_json::from_value(raw).map_err(|e| laravel::abort_with(422, e.to_string()))?;
    let svc = DataService { engine: &engine, principal: admin_principal(&admin), ip, locale: None, depth: 0 };
    Ok(Json(json!({ "data": svc.aggregate(&q).await? })))
}

/// `GET /admin/dashboards/{key}`
pub async fn show(_: Authenticated<Admin>, engine: Inject<Engine>, Params(key): Params<String>) -> laravel::Result<Json<Value>> {
    let def = engine.dashboard(&key).await.map_err(error::port)?;
    Ok(Json(json!({ "data": def })))
}

/// `PUT /admin/dashboards/{key}` with `{ "widgets": [...] }`.
pub async fn save(
    Authenticated(admin): Authenticated<Admin>,
    engine: Inject<Engine>,
    Params(key): Params<String>,
    request: Request,
) -> laravel::Result<Json<Value>> {
    // Dashboards are shared by every tenant, so only the platform edits them.
    crate::http::handlers::access::require_platform(&admin)?;
    majan_core::ident::Ident::parse(&key).map_err(error::core)?;
    let raw: Value = request.json()?;
    let widgets: Vec<dashboard::Widget> = serde_json::from_value(raw.get("widgets").cloned().unwrap_or(json!([])))
        .map_err(|e| laravel::abort_with(422, e.to_string()))?;
    for w in &widgets {
        w.validate_layout().map_err(error::core)?;
    }
    let def = json!({ "widgets": widgets });
    engine.save_dashboard(&key, &def).await.map_err(error::port)?;
    Ok(Json(json!({ "data": def })))
}
