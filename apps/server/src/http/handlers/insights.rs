//! Dynamic dashboards: run a widget query and store dashboard layouts.
use laravel::prelude::*;
use majan_core::dashboard::{Dashboard, WidgetQuery};
use majan_core::ddl::Catalog;
use majan_core::ports::SchemaRepository;
use serde_json::{Value, json};

use crate::http::error;
use crate::http::handlers::access::require_platform;
use crate::http::handlers::collections::visible_to;
use crate::http::handlers::items::admin_principal;
use crate::models::Admin;
use crate::services::data::DataService;
use crate::services::engine::Engine;

/// The home dashboard every panel account lands on; it can be emptied, never deleted.
const MAIN: &str = "main";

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
    let svc = DataService {
        engine: &engine,
        principal: admin_principal(&admin),
        ip,
        locale: None,
        depth: 0,
    };
    Ok(Json(json!({ "data": svc.aggregate(&q).await? })))
}

/// A stored definition; one that no longer parses reads as empty rather than failing the page.
fn parse(raw: Value) -> Dashboard {
    serde_json::from_value(raw).unwrap_or_default()
}

/// Cuts dashboards to what `admin` may read (super admins see all of them).
struct Viewer(Option<Vec<String>>);

impl Viewer {
    async fn of(engine: &Engine, admin: &Admin, request: &Request) -> laravel::Result<Self> {
        Ok(Viewer(visible_to(engine, admin, request).await?))
    }

    fn cut(&self, d: Dashboard) -> Dashboard {
        match &self.0 {
            None => d,
            Some(names) => d.for_viewer(|c| names.iter().any(|n| n == c)),
        }
    }
}

/// `GET /admin/dashboards`: key, name and widget count of every dashboard the
/// caller has something to see on; `main` is always listed first.
pub async fn index(
    Authenticated(admin): Authenticated<Admin>,
    engine: Inject<Engine>,
    request: Request,
) -> laravel::Result<Json<Value>> {
    let viewer = Viewer::of(&engine, &admin, &request).await?;
    let platform = viewer.0.is_none();
    let mut out = vec![json!({ "key": MAIN, "name": {}, "widgets": 0 })];
    for (key, def) in engine.dashboards().await.map_err(error::port)? {
        let d = viewer.cut(parse(def));
        let entry = json!({ "key": key, "name": d.name, "widgets": d.widgets.len() });
        if key == MAIN {
            out[0] = entry;
        } else if platform || !d.widgets.is_empty() {
            out.push(entry);
        }
    }
    Ok(Json(json!({ "data": out })))
}

/// `GET /admin/dashboards/{key}`
pub async fn show(
    Authenticated(admin): Authenticated<Admin>,
    engine: Inject<Engine>,
    Params(key): Params<String>,
    request: Request,
) -> laravel::Result<Json<Value>> {
    let viewer = Viewer::of(&engine, &admin, &request).await?;
    let def = parse(engine.dashboard(&key).await.map_err(error::port)?);
    Ok(Json(json!({ "data": viewer.cut(def) })))
}

/// `PUT /admin/dashboards/{key}` with the whole dashboard. Super admins only.
pub async fn save(
    Authenticated(admin): Authenticated<Admin>,
    engine: Inject<Engine>,
    Params(key): Params<String>,
    request: Request,
) -> laravel::Result<Json<Value>> {
    require_platform(&admin)?;
    majan_core::ident::Ident::parse(&key).map_err(error::core)?;
    let raw: Value = request.json()?;
    let def: Dashboard = serde_json::from_value(raw).map_err(|e| laravel::abort_with(422, e.to_string()))?;
    let catalog: Catalog = engine
        .list()
        .await
        .map_err(error::port)?
        .into_iter()
        .map(|c| (c.name.to_string(), c))
        .collect();
    def.check(&catalog).map_err(error::core)?;
    let stored = serde_json::to_value(&def).map_err(|e| laravel::abort_with(500, e.to_string()))?;
    engine.save_dashboard(&key, &stored).await.map_err(error::port)?;
    audit(
        &engine,
        &admin,
        &request,
        "update",
        json!({ "key": key, "dashboard": stored }),
    )
    .await;
    Ok(Json(json!({ "data": stored })))
}

/// `DELETE /admin/dashboards/{key}`. Super admins only; `main` cannot go.
pub async fn destroy(
    Authenticated(admin): Authenticated<Admin>,
    engine: Inject<Engine>,
    Params(key): Params<String>,
    request: Request,
) -> laravel::Result<Json<Value>> {
    require_platform(&admin)?;
    if key == MAIN {
        return Err(laravel::abort_with(
            422,
            "the home dashboard cannot be deleted; remove its widgets instead",
        ));
    }
    if !engine.delete_dashboard(&key).await.map_err(error::port)? {
        return Err(laravel::abort_with(404, "no such dashboard"));
    }
    audit(&engine, &admin, &request, "delete", json!({ "key": key })).await;
    Ok(Json(json!({ "data": { "key": key } })))
}

async fn audit(engine: &Engine, admin: &Admin, request: &Request, action: &str, payload: Value) {
    let entry = majan_core::ports::AuditEntry {
        actor: format!("admin:{}", admin.id),
        action: action.into(),
        collection: "majan_dashboards".into(),
        item: None,
        ip: Some(request.ip().to_string()),
        payload: Some(payload),
    };
    if let Err(e) = majan_core::ports::AuditLog::record(engine, entry).await {
        tracing::error!(error = %e, "audit log write failed");
    }
}
