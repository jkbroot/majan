//! Flows: definitions, manual runs, run history, approvals and webhooks.
use majan_core::flow::{Flow, Trigger};
use majan_core::permission::Principal;
use hmac::{Hmac, Mac};
use laravel::prelude::*;
use serde_json::{Value, json};
use sha2::Sha256;
use sqlx::Row;

use super::access::require_platform;
use crate::http::handlers::items::admin_principal;
use crate::models::Admin;
use crate::services::engine::Engine;
use crate::services::flows;

fn db(e: sqlx::Error) -> laravel::Error {
    laravel::Error::msg(e.to_string())
}

/// Whose flows the caller manages: `None` for platform admins (base flows),
/// `Some(t)` for an admin of tenant `t` in a schema-per-tenant install.
/// Decided by the account, never by the request's scope.
fn owner_of(admin: &Admin) -> laravel::Result<Option<i64>> {
    if require_platform(admin).is_ok() {
        return Ok(None);
    }
    match admin.tenant_id {
        Some(t) if admin.super_admin && crate::services::tenancy::per_schema() => Ok(Some(t)),
        Some(_) if admin.super_admin => Err(laravel::abort_with(409, "tenant flows need schema_per_tenant")),
        _ => Err(laravel::abort_with(403, "only platform or tenant admins can manage flows")),
    }
}

/// The caller's own flow `key`, or 404.
async fn own(engine: &Engine, key: &str, owner: Option<i64>) -> laravel::Result<flows::FlowRecord> {
    flows::load_owned(engine, key, owner).await?.or_abort(404)
}

async fn audit(engine: &Engine, admin: &Admin, action: &str, key: &str, owner: Option<i64>) {
    let entry = majan_core::ports::AuditEntry {
        actor: format!("admin:{}", admin.id),
        action: action.into(),
        collection: "majan_flows".into(),
        item: None,
        ip: None,
        payload: Some(json!({ "key": key })),
    };
    if let Err(e) = crate::services::engine::record_in(engine.pool(), entry, owner).await {
        tracing::error!(error = %e, "audit log write failed");
    }
}

pub async fn index(Authenticated(admin): Authenticated<Admin>, engine: Inject<Engine>) -> laravel::Result<Json<Value>> {
    let owner = owner_of(&admin)?;
    // Each owner lists its own flows only: base flow definitions may carry
    // request URLs and headers that are the platform's business.
    let rows = sqlx::query(
        "SELECT f.definition, f.version, f.updated_at,
                (SELECT json_build_object('status', r.status, 'at', r.created_at) FROM majan_flow_runs r
                  WHERE r.flow_key = f.key AND r.tenant_id IS NOT DISTINCT FROM f.tenant_id ORDER BY r.id DESC LIMIT 1) AS last_run,
                (SELECT COUNT(*) FROM majan_flow_runs r
                  WHERE r.flow_key = f.key AND r.tenant_id IS NOT DISTINCT FROM f.tenant_id AND r.status = 'waiting') AS waiting
         FROM majan_flows f WHERE f.tenant_id IS NOT DISTINCT FROM $1 ORDER BY f.key",
    )
    .bind(owner)
    .fetch_all(engine.pool())
    .await
    .map_err(db)?;
    let mut data = Vec::new();
    for r in rows {
        let def: sqlx::types::Json<Value> = r.try_get("definition").map_err(db)?;
        let last: Option<sqlx::types::Json<Value>> = r.try_get("last_run").map_err(db)?;
        let waiting: i64 = r.try_get("waiting").map_err(db)?;
        data.push(json!({ "flow": def.0, "last_run": last.map(|j| j.0), "waiting": waiting }));
    }
    Ok(Json(json!({ "data": data })))
}

pub async fn show(Authenticated(admin): Authenticated<Admin>, engine: Inject<Engine>, Params(key): Params<String>) -> laravel::Result<Json<Value>> {
    let owner = owner_of(&admin)?;
    let rec = flows::load_owned(&engine, &key, owner).await?.or_abort(404)?;
    // A tenant's webhook names the tenant in its path.
    let hook = match owner {
        Some(t) => {
            let slug: String = sqlx::query_scalar("SELECT slug FROM majan_tenants WHERE id = $1").bind(t).fetch_one(engine.pool()).await.map_err(db)?;
            format!("/flows/hooks/{slug}/{key}")
        }
        None => format!("/flows/hooks/{key}"),
    };
    // The webhook secret is shown so it can be configured on the sending side.
    Ok(Json(json!({ "data": { "flow": rec.flow, "secret": rec.secret, "hook": hook } })))
}

/// `PUT /admin/flows/{key}`: validates and stores a new version.
pub async fn save(Authenticated(admin): Authenticated<Admin>, engine: Inject<Engine>, Params(key): Params<String>, request: Request) -> laravel::Result<Json<Value>> {
    let owner = owner_of(&admin)?;
    let raw: Value = request.json()?;
    let flow: Flow = serde_json::from_value(raw).map_err(|e| laravel::abort_with(422, e.to_string()))?;
    let flow = flows::save(&engine, &key, owner, flow).await?;
    audit(&engine, &admin, "flow_save", &key, owner).await;
    Ok(Json(json!({ "data": flow })))
}

pub async fn destroy(Authenticated(admin): Authenticated<Admin>, engine: Inject<Engine>, Params(key): Params<String>) -> laravel::Result<StatusCode> {
    let owner = owner_of(&admin)?;
    let n = sqlx::query("DELETE FROM majan_flows WHERE key = $1 AND tenant_id IS NOT DISTINCT FROM $2")
        .bind(&key)
        .bind(owner)
        .execute(engine.pool())
        .await
        .map_err(db)?
        .rows_affected();
    if n == 0 {
        laravel::abort!(404);
    }
    audit(&engine, &admin, "flow_delete", &key, owner).await;
    Ok(StatusCode::NO_CONTENT)
}

/// `POST /admin/flows/{key}/run`: manual trigger with an optional payload.
pub async fn run(Authenticated(admin): Authenticated<Admin>, engine: Inject<Engine>, Params(key): Params<String>, request: Request) -> laravel::Result<(StatusCode, Json<Value>)> {
    let owner = owner_of(&admin)?;
    let body: Value = request.json().unwrap_or(Value::Null);
    let rec = own(&engine, &key, owner).await?;
    // `{"test": true, "trigger": {...}}` runs any flow (even inactive) with sample
    // trigger data shaped like the real one; otherwise this is a manual run.
    let trigger = if body.get("test").and_then(Value::as_bool) == Some(true) {
        let mut t = body.get("trigger").cloned().filter(Value::is_object).unwrap_or_else(|| json!({}));
        t["type"] = json!("test");
        t["user"] = json!(admin.id);
        t
    } else {
        if !rec.flow.active {
            laravel::abort!(422, "the flow is inactive");
        }
        json!({ "type": "manual", "payload": body, "user": admin.id })
    };
    let id = flows::start(&engine, rec, trigger, admin_principal(&admin), 0).await?;
    audit(&engine, &admin, "flow_run", &key, owner).await;
    Ok((StatusCode::ACCEPTED, Json(json!({ "data": { "run": id } }))))
}

#[laravel::query]
pub struct RunsParams {
    status: Option<String>,
    limit: Option<i64>,
}

pub async fn runs(Authenticated(admin): Authenticated<Admin>, engine: Inject<Engine>, Params(key): Params<String>, Query(p): Query<RunsParams>) -> laravel::Result<Json<Value>> {
    // Run history holds trigger data that may include fields other admins
    // cannot read: only the flow's owner (platform or tenant admins) sees it.
    let owner = owner_of(&admin)?;
    own(&engine, &key, owner).await?;
    let data: sqlx::types::Json<Value> = sqlx::query_scalar(
        "SELECT COALESCE(json_agg(t), '[]'::json) FROM (
           SELECT id, flow_version, status, waiting_for, resume_at, current_node, error, created_at, updated_at,
                  jsonb_array_length(steps) AS step_count
           FROM majan_flow_runs WHERE flow_key = $1 AND tenant_id IS NOT DISTINCT FROM $4 AND ($2::text IS NULL OR status = $2)
           ORDER BY id DESC LIMIT $3) t",
    )
    .bind(&key)
    .bind(p.status.filter(|s| !s.is_empty()))
    .bind(p.limit.unwrap_or(50).clamp(1, 200))
    .bind(owner)
    .fetch_one(engine.pool())
    .await
    .map_err(db)?;
    Ok(Json(json!({ "data": data.0 })))
}

pub async fn run_show(Authenticated(admin): Authenticated<Admin>, engine: Inject<Engine>, Params(id): Params<i64>) -> laravel::Result<Json<Value>> {
    let owner = owner_of(&admin)?;
    let row: Option<sqlx::types::Json<Value>> = sqlx::query_scalar(
        "SELECT row_to_json(t) FROM (SELECT id, flow_key, flow_version, status, waiting_for, resume_at, current_node, attempt,
           context, steps, output, error, created_at, updated_at FROM majan_flow_runs WHERE id = $1 AND tenant_id IS NOT DISTINCT FROM $2) t",
    )
    .bind(id)
    .bind(owner)
    .fetch_optional(engine.pool())
    .await
    .map_err(db)?;
    let mut run = row.or_abort(404)?.0;
    if owner.is_some()
        && let Some(Principal::Admin { id, .. }) = run["context"].get("$accountability").cloned().and_then(|a| serde_json::from_value(a).ok())
    {
        // A platform admin who triggered a tenant's flow stays unnamed to the tenant.
        let platform: bool = sqlx::query_scalar("SELECT tenant_id IS NULL FROM majan_admins WHERE id = $1")
            .bind(id)
            .fetch_optional(engine.pool())
            .await
            .map_err(db)?
            .unwrap_or(false);
        if platform {
            run["context"]["$accountability"] = json!("platform");
        }
    }
    Ok(Json(json!({ "data": run })))
}

#[derive(serde::Deserialize)]
struct Decision {
    approved: bool,
}

/// `POST /admin/flows/runs/{id}/approve` `{approved}`: answers a wait_for_approval step.
pub async fn approve(Authenticated(admin): Authenticated<Admin>, engine: Inject<Engine>, Params(id): Params<i64>, request: Request) -> laravel::Result<StatusCode> {
    // Only holders of the policy named by the approval step (or super admins) may decide.
    let state = flows::load_run(&engine, id).await?.or_abort(404)?;
    let required = state
        .current
        .as_ref()
        .and_then(|n| state.flow.nodes.get(n))
        .and_then(|n| match &n.operation {
            majan_core::flow::Operation::WaitForApproval { policy, .. } => Some(policy.clone()),
            _ => None,
        });
    // A private flow's run is decided by its own tenant's accounts only.
    if state.owner.is_some() && admin.tenant_id != state.owner {
        laravel::abort!(404);
    }
    // Tenant admins only see runs of their own tenant.
    if let Some(mine) = crate::services::tenancy::current_tenant() {
        let run_scope = serde_json::from_value::<Option<crate::services::tenancy::Scope>>(state.ctx["$tenant"].clone()).ok().flatten();
        if run_scope != Some(crate::services::tenancy::Scope::Tenant(mine)) {
            laravel::abort!(404);
        }
    }
    if !admin.super_admin {
        let ip = request.ip().to_string();
        let access = crate::services::access::resolve(&engine, &admin_principal(&admin), Some(&ip)).await?;
        if !required.is_some_and(|p| access.policies.contains(&p)) {
            laravel::abort!(403, "you are not allowed to decide this approval");
        }
    }
    let raw: Value = request.json()?;
    let d: Decision = serde_json::from_value(raw).map_err(|e| laravel::abort_with(422, e.to_string()))?;
    if !flows::claim(&engine, id, "approval").await? {
        laravel::abort!(409, "this run is not waiting for an approval");
    }
    crate::services::notifications::close_approval(&engine, id).await?;
    flows::resume(&engine, id, Some(d.approved)).await?;
    Ok(StatusCode::ACCEPTED)
}

/// `POST /admin/flows/runs/{id}/retry`: re-runs a failed run from the step that failed.
pub async fn retry(Authenticated(admin): Authenticated<Admin>, engine: Inject<Engine>, Params(id): Params<i64>) -> laravel::Result<StatusCode> {
    let owner = owner_of(&admin)?;
    let n = sqlx::query(
        "UPDATE majan_flow_runs SET status = 'running', error = NULL, attempt = 0, updated_at = now()
         WHERE id = $1 AND tenant_id IS NOT DISTINCT FROM $2 AND status = 'failed' AND current_node IS NOT NULL",
    )
        .bind(id)
        .bind(owner)
        .execute(engine.pool())
        .await
        .map_err(db)?
        .rows_affected();
    if n == 0 {
        laravel::abort!(409, "only failed runs can be retried");
    }
    flows::resume(&engine, id, None).await?;
    Ok(StatusCode::ACCEPTED)
}

/// `POST /flows/hooks/{key}`: public webhook. With `require_signature`, the
/// `X-Majan-Signature` header must be the hex HMAC-SHA256 of the raw body
/// (`X-Asas-Signature`, from before the rename, is still accepted).
pub async fn webhook(engine: Inject<Engine>, Params(key): Params<String>, request: Request) -> laravel::Result<(StatusCode, Json<Value>)> {
    let rec = flows::load_owned(&engine, &key, None).await?.or_abort(404)?;
    hook(&engine, rec, request).await
}

/// `POST /flows/hooks/{tenant}/{key}`: webhook of a tenant's own flow. The
/// tenant comes from the path and must own the flow; the run is pinned to it.
pub async fn tenant_webhook(engine: Inject<Engine>, Params((tenant, key)): Params<(String, String)>, request: Request) -> laravel::Result<(StatusCode, Json<Value>)> {
    let owner = crate::services::tenancy::lookup(&tenant).await?.or_abort(404)?;
    let rec = flows::load_owned(&engine, &key, Some(owner)).await?.or_abort(404)?;
    hook(&engine, rec, request).await
}

async fn hook(engine: &Engine, rec: flows::FlowRecord, request: Request) -> laravel::Result<(StatusCode, Json<Value>)> {
    let Trigger::Webhook { require_signature } = rec.flow.trigger else { laravel::abort!(404) };
    if !rec.flow.active {
        laravel::abort!(404);
    }
    let body = request.content().map(|b| b.to_vec()).unwrap_or_default();
    if require_signature {
        let given = request.header("x-majan-signature").or_else(|| request.header("x-asas-signature")).and_then(|h| hex::decode(h.trim()).ok()).unwrap_or_default();
        let mut mac = Hmac::<Sha256>::new_from_slice(rec.secret.clone().unwrap_or_default().as_bytes()).map_err(|e| laravel::Error::msg(e.to_string()))?;
        mac.update(&body);
        if mac.verify_slice(&given).is_err() {
            laravel::abort!(401, "invalid signature");
        }
    }
    let payload: Value = serde_json::from_slice(&body).unwrap_or_else(|_| Value::String(String::from_utf8_lossy(&body).chars().take(65_536).collect()));
    let trigger = json!({ "type": "webhook", "payload": payload });
    let id = flows::start(engine, rec, trigger, Principal::Public, 0).await?;
    Ok((StatusCode::ACCEPTED, Json(json!({ "run": id }))))
}
