//! `/admin/branches`: database branches and promoting their model to main.
//! Platform super admins only; create, promote and delete are audited as
//! `branch`.
use laravel::prelude::*;
use majan_core::branch::Data;
use majan_core::ports::{AuditEntry, AuditLog};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::http::handlers::access::require_platform;
use crate::models::Admin;
use crate::services::branches::{self, PromoteError};
use crate::services::engine::Engine;
use crate::services::schema::ApplyError;

fn parse<T: serde::de::DeserializeOwned>(request: &Request) -> laravel::Result<T> {
    let raw: Value = request.json()?;
    serde_json::from_value(raw).map_err(|e| laravel::abort_with(422, format!("invalid request: {e}")))
}

async fn audit(engine: &Engine, admin: &Admin, request: &Request, name: &str, mut payload: Value) {
    payload["name"] = json!(name);
    let entry = AuditEntry {
        actor: format!("admin:{}", admin.id),
        action: "branch".into(),
        collection: "majan_branches".into(),
        item: None,
        ip: Some(request.ip().to_string()),
        payload: Some(payload),
    };
    if let Err(e) = engine.record(entry).await {
        tracing::error!(error = %e, "audit log write failed");
    }
}

/// `GET /admin/branches`
pub async fn index(Authenticated(admin): Authenticated<Admin>, engine: Inject<Engine>) -> laravel::Result<Json<Value>> {
    require_platform(&admin)?;
    let list = branches::list(&engine).await?;
    Ok(Json(json!({ "data": list, "current": branches::current() })))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct CreateBody {
    name: String,
    #[serde(default)]
    data: Option<String>,
}

/// `POST /admin/branches` with `{name, data}`.
pub async fn create(
    Authenticated(admin): Authenticated<Admin>,
    engine: Inject<Engine>,
    request: Request,
) -> laravel::Result<(StatusCode, Json<Value>)> {
    require_platform(&admin)?;
    let body: CreateBody = parse(&request)?;
    let data = Data::parse(body.data.as_deref()).map_err(crate::http::error::core)?;
    let actor = branches::Actor {
        admin: Some(admin.id),
        ip: Some(request.ip().to_string()),
    };
    // The service writes the audit entry once the work is done.
    let b = branches::create(&engine, &body.name, data, actor).await?;
    Ok((StatusCode::CREATED, Json(json!({ "data": b }))))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct DiffBody {
    #[serde(default)]
    allow_delete: bool,
}

/// `POST /admin/branches/{name}/diff` with `{allow_delete}`.
pub async fn diff(
    Authenticated(admin): Authenticated<Admin>,
    engine: Inject<Engine>,
    Params(name): Params<String>,
    request: Request,
) -> laravel::Result<Json<Value>> {
    require_platform(&admin)?;
    let name = branches::name(&name)?;
    let body: DiffBody = parse(&request)?;
    let (d, branch_hash) = branches::diff(&engine, &name, body.allow_delete).await?;
    Ok(Json(json!({ "data": d, "branch_hash": branch_hash })))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PromoteBody {
    #[serde(default)]
    allow_delete: bool,
    hash: String,
    branch_hash: String,
}

/// `POST /admin/branches/{name}/promote` with `{allow_delete, hash, branch_hash}`:
/// answers like `/admin/schema/apply`, plus 409 with `branch_hash` when the
/// branch changed since the diff.
pub async fn promote(
    Authenticated(admin): Authenticated<Admin>,
    engine: Inject<Engine>,
    Params(name): Params<String>,
    request: Request,
) -> laravel::Result<Response> {
    require_platform(&admin)?;
    let name = branches::name(&name)?;
    let body: PromoteBody = parse(&request)?;
    match branches::promote(&engine, &name, body.allow_delete, &body.hash, &body.branch_hash).await {
        Ok(d) => {
            let applied: Vec<_> = d.changes.iter().filter(|c| !c.skipped).collect();
            audit(
                &engine,
                &admin,
                &request,
                name.as_str(),
                json!({
                    "op": "promote",
                    "branch_hash": body.branch_hash,
                    "allow_delete": body.allow_delete,
                    "changes": applied,
                }),
            )
            .await;
            if !applied.is_empty() {
                crate::services::realtime::publish(crate::services::realtime::Event::Schema { collection: None }).await;
            }
            Ok(Json(json!({ "data": d })).into_response())
        }
        Err(PromoteError::BranchChanged { branch_hash }) => Ok((
            StatusCode::CONFLICT,
            Json(json!({
                "message": "the branch model changed since the diff; review it again",
                "branch_hash": branch_hash,
            })),
        )
            .into_response()),
        Err(PromoteError::Apply(ApplyError::Changed { hash })) => Ok((
            StatusCode::CONFLICT,
            Json(json!({ "message": "the data model changed since the diff; review it again", "hash": hash })),
        )
            .into_response()),
        Err(PromoteError::Apply(ApplyError::Conflicts(d))) => Ok((
            StatusCode::UNPROCESSABLE_ENTITY,
            Json(json!({ "message": "the snapshot changes field types or relations", "data": d })),
        )
            .into_response()),
        Err(PromoteError::Apply(ApplyError::Failed(e))) => Err(e),
    }
}

/// `DELETE /admin/branches/{name}`
pub async fn destroy(
    Authenticated(admin): Authenticated<Admin>,
    engine: Inject<Engine>,
    Params(name): Params<String>,
    request: Request,
) -> laravel::Result<StatusCode> {
    require_platform(&admin)?;
    let name = branches::name(&name)?;
    let actor = branches::Actor {
        admin: Some(admin.id),
        ip: Some(request.ip().to_string()),
    };
    branches::delete(&engine, &name, actor).await?;
    Ok(StatusCode::NO_CONTENT)
}
