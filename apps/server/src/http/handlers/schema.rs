//! `/admin/schema/*`: data model snapshots for moving a model between
//! installs. Platform super admins only; applies are audited.
use laravel::prelude::*;
use majan_core::ports::{AuditEntry, AuditLog};
use majan_core::snapshot::Snapshot;
use serde::Deserialize;
use serde_json::{Value, json};

use crate::http::handlers::access::require_platform;
use crate::models::Admin;
use crate::services::engine::Engine;
use crate::services::schema::{self, ApplyError};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Body {
    snapshot: Snapshot,
    #[serde(default)]
    allow_delete: bool,
    /// The hash a reviewed diff was computed against.
    #[serde(default)]
    hash: Option<String>,
}

fn body(request: &Request) -> laravel::Result<Body> {
    let raw: Value = request.json()?;
    serde_json::from_value(raw).map_err(|e| laravel::abort_with(422, format!("invalid snapshot: {e}")))
}

/// `GET /admin/schema/snapshot`
pub async fn snapshot(Authenticated(admin): Authenticated<Admin>, engine: Inject<Engine>) -> laravel::Result<Response> {
    require_platform(&admin)?;
    let s = schema::take(&engine).await?;
    let name = format!("majan-schema-{}.json", &s.hash[..8.min(s.hash.len())]);
    Ok((
        [("content-disposition", format!("attachment; filename=\"{name}\""))],
        Json(s),
    )
        .into_response())
}

/// `GET /admin/types.ts`: TypeScript declarations of the data model, for
/// `createClient<Schema>()` in `@majan/sdk`.
pub async fn types(Authenticated(admin): Authenticated<Admin>, engine: Inject<Engine>) -> laravel::Result<Response> {
    require_platform(&admin)?;
    let ts = schema::typescript(&engine).await?;
    Ok((
        [
            ("content-type", "text/plain; charset=utf-8"),
            ("content-disposition", "attachment; filename=\"majan.d.ts\""),
        ],
        ts,
    )
        .into_response())
}

/// `POST /admin/schema/diff` with `{snapshot, allow_delete}`: changes only listed.
pub async fn diff(
    Authenticated(admin): Authenticated<Admin>,
    engine: Inject<Engine>,
    request: Request,
) -> laravel::Result<Json<Value>> {
    require_platform(&admin)?;
    let b = body(&request)?;
    let d = schema::diff(&engine, &b.snapshot, b.allow_delete).await?;
    Ok(Json(json!({ "data": d })))
}

/// `POST /admin/schema/apply` with `{snapshot, allow_delete, hash}`.
pub async fn apply(
    Authenticated(admin): Authenticated<Admin>,
    engine: Inject<Engine>,
    request: Request,
) -> laravel::Result<Response> {
    require_platform(&admin)?;
    let b = body(&request)?;
    match schema::apply(&engine, &b.snapshot, b.allow_delete, b.hash.as_deref()).await {
        Ok(d) => {
            let applied: Vec<_> = d.changes.iter().filter(|c| !c.skipped).collect();
            let entry = AuditEntry {
                actor: format!("admin:{}", admin.id),
                action: "apply".into(),
                collection: "majan_schema".into(),
                item: None,
                ip: Some(request.ip().to_string()),
                payload: Some(json!({ "hash": b.snapshot.hash, "allow_delete": b.allow_delete, "changes": applied })),
            };
            if let Err(e) = engine.record(entry).await {
                tracing::error!(error = %e, "audit log write failed");
            }
            if !applied.is_empty() {
                crate::services::realtime::publish(crate::services::realtime::Event::Schema { collection: None }).await;
            }
            Ok(Json(json!({ "data": d })).into_response())
        }
        Err(ApplyError::Changed { hash }) => Ok((
            StatusCode::CONFLICT,
            Json(json!({ "message": "the data model changed since the diff; review it again", "hash": hash })),
        )
            .into_response()),
        Err(ApplyError::Conflicts(d)) => Ok((
            StatusCode::UNPROCESSABLE_ENTITY,
            Json(json!({ "message": "the snapshot changes field types or relations", "data": d })),
        )
            .into_response()),
        Err(ApplyError::Failed(e)) => Err(e),
    }
}

fn adopt_request(request: &Request) -> laravel::Result<crate::services::adopt::Request> {
    let raw: Value = request.json()?;
    serde_json::from_value(raw).map_err(|e| laravel::abort_with(422, format!("invalid request: {e}")))
}

/// `GET /admin/schema/adopt`: schemas of this database with tables to adopt.
pub async fn adopt_schemas(
    Authenticated(admin): Authenticated<Admin>,
    engine: Inject<Engine>,
) -> laravel::Result<Json<Value>> {
    require_platform(&admin)?;
    let list = crate::services::adopt::schemas(&engine).await?;
    Ok(Json(json!({ "data": list })))
}

/// `POST /admin/schema/adopt/preview` with `{schema, tables?, names?}`: nothing is stored.
pub async fn adopt_preview(
    Authenticated(admin): Authenticated<Admin>,
    engine: Inject<Engine>,
    request: Request,
) -> laravel::Result<Json<Value>> {
    require_platform(&admin)?;
    let req = adopt_request(&request)?;
    let plan = crate::services::adopt::preview(&engine, &req).await?;
    Ok(Json(json!({ "data": plan })))
}

/// `POST /admin/schema/adopt` with `{schema, tables?, names?}`: adopts or refreshes.
pub async fn adopt(
    Authenticated(admin): Authenticated<Admin>,
    engine: Inject<Engine>,
    request: Request,
) -> laravel::Result<Json<Value>> {
    require_platform(&admin)?;
    let req = adopt_request(&request)?;
    let plan = crate::services::adopt::apply(&engine, &req).await?;
    let entry = AuditEntry {
        actor: format!("admin:{}", admin.id),
        action: "adopt".into(),
        collection: "majan_schema".into(),
        item: None,
        ip: Some(request.ip().to_string()),
        payload: Some(json!({ "schema": req.schema, "adopted": plan.adopted })),
    };
    if let Err(e) = engine.record(entry).await {
        tracing::error!(error = %e, "audit log write failed");
    }
    if !plan.upsert.is_empty() {
        crate::services::realtime::publish(crate::services::realtime::Event::Schema { collection: None }).await;
    }
    Ok(Json(json!({ "data": plan })))
}
