//! Plugins and templates (platform super admins only).
use majan_core::plugin::Plugin;
use majan_core::template::Template;
use laravel::prelude::*;
use serde_json::{Value, json};

use super::access::require_platform;
use crate::models::Admin;
use crate::services::engine::Engine;
use crate::services::{plugins, templates};

fn parse<T: serde::de::DeserializeOwned>(raw: Value) -> laravel::Result<T> {
    serde_json::from_value(raw).map_err(|e| laravel::abort_with(422, e.to_string()))
}

pub async fn index(Authenticated(admin): Authenticated<Admin>, engine: Inject<Engine>) -> laravel::Result<Json<Value>> {
    require_platform(&admin)?;
    let mut data = Vec::new();
    for p in plugins::list(&engine).await? {
        let used: Vec<Value> = plugins::references(&engine, &p.plugin.id)
            .await?
            .into_iter()
            .map(|(by, operation)| json!({ "by": by, "operation": operation }))
            .collect();
        let mut v = p.to_json();
        v["used_by"] = Value::Array(used);
        data.push(v);
    }
    Ok(Json(json!({ "data": data })))
}

pub async fn show(
    Authenticated(admin): Authenticated<Admin>,
    engine: Inject<Engine>,
    Params(id): Params<String>,
) -> laravel::Result<Json<Value>> {
    require_platform(&admin)?;
    let p = plugins::load(&engine, &id).await?.or_abort(404)?;
    Ok(Json(json!({ "data": p.to_json() })))
}

/// `PUT /admin/plugins/{id}`: installs or upgrades a plugin manifest.
pub async fn save(
    Authenticated(admin): Authenticated<Admin>,
    engine: Inject<Engine>,
    Params(id): Params<String>,
    request: Request,
) -> laravel::Result<Json<Value>> {
    require_platform(&admin)?;
    let plugin: Plugin = parse(request.json()?)?;
    if plugin.id != id {
        return Err(laravel::abort_with(422, "the manifest id does not match the address"));
    }
    plugins::save(&engine, &plugin).await?;
    let p = plugins::load(&engine, &id).await?.or_abort(404)?;
    Ok(Json(json!({ "data": p.to_json() })))
}

/// `PATCH /admin/plugins/{id}`: `{"enabled": bool}`.
pub async fn update(
    Authenticated(admin): Authenticated<Admin>,
    engine: Inject<Engine>,
    Params(id): Params<String>,
    request: Request,
) -> laravel::Result<Json<Value>> {
    require_platform(&admin)?;
    let body: Value = request.json()?;
    let enabled = body
        .get("enabled")
        .and_then(Value::as_bool)
        .ok_or_else(|| laravel::abort_with(422, "`enabled` must be true or false"))?;
    if !plugins::set_enabled(&engine, &id, enabled).await? {
        return Err(laravel::abort_with(404, "unknown plugin"));
    }
    let p = plugins::load(&engine, &id).await?.or_abort(404)?;
    Ok(Json(json!({ "data": p.to_json() })))
}

pub async fn destroy(
    Authenticated(admin): Authenticated<Admin>,
    engine: Inject<Engine>,
    Params(id): Params<String>,
) -> laravel::Result<StatusCode> {
    require_platform(&admin)?;
    if !plugins::delete(&engine, &id).await? {
        return Err(laravel::abort_with(404, "unknown plugin"));
    }
    Ok(StatusCode::NO_CONTENT)
}

/// `POST /admin/plugins/{id}/operations/{op}/run`: a test run with `{"input": {...}}`.
pub async fn run(
    Authenticated(admin): Authenticated<Admin>,
    engine: Inject<Engine>,
    Params((id, op)): Params<(String, String)>,
    request: Request,
) -> laravel::Result<Json<Value>> {
    require_platform(&admin)?;
    let body: Value = request.json().unwrap_or(Value::Null);
    let input = body.get("input").cloned().unwrap_or(Value::Null);
    let output = plugins::run(&engine, &id, &op, &input).await?;
    Ok(Json(json!({ "data": output })))
}

/// `GET /admin/templates`: the built-in templates (summaries).
pub async fn templates_index(Authenticated(admin): Authenticated<Admin>) -> laravel::Result<Json<Value>> {
    require_platform(&admin)?;
    let data: Vec<Value> = majan_core::template::builtin()
        .iter()
        .map(majan_core::template::summary)
        .collect();
    Ok(Json(json!({ "data": data })))
}

pub async fn templates_show(
    Authenticated(admin): Authenticated<Admin>,
    Params(id): Params<String>,
) -> laravel::Result<Json<Value>> {
    require_platform(&admin)?;
    Ok(Json(json!({ "data": templates::builtin(&id)? })))
}

/// A template from the body (`{"template": {...}}`) or a built-in by id.
fn body_template(raw: Value) -> laravel::Result<Template> {
    parse(
        raw.get("template")
            .cloned()
            .ok_or_else(|| laravel::abort_with(422, "`template` is required"))?,
    )
}

pub async fn templates_preview(
    Authenticated(admin): Authenticated<Admin>,
    engine: Inject<Engine>,
    Params(id): Params<String>,
) -> laravel::Result<Json<Value>> {
    require_platform(&admin)?;
    let t = templates::builtin(&id)?;
    Ok(Json(json!({ "data": templates::preview(&engine, &t).await? })))
}

pub async fn templates_apply(
    Authenticated(admin): Authenticated<Admin>,
    engine: Inject<Engine>,
    Params(id): Params<String>,
) -> laravel::Result<Json<Value>> {
    require_platform(&admin)?;
    let t = templates::builtin(&id)?;
    Ok(Json(json!({ "data": templates::apply(&engine, &t).await? })))
}

/// `POST /admin/templates/preview`: an imported template.
pub async fn templates_preview_body(
    Authenticated(admin): Authenticated<Admin>,
    engine: Inject<Engine>,
    request: Request,
) -> laravel::Result<Json<Value>> {
    require_platform(&admin)?;
    let t = body_template(request.json()?)?;
    Ok(Json(json!({ "data": templates::preview(&engine, &t).await? })))
}

pub async fn templates_apply_body(
    Authenticated(admin): Authenticated<Admin>,
    engine: Inject<Engine>,
    request: Request,
) -> laravel::Result<Json<Value>> {
    require_platform(&admin)?;
    let t = body_template(request.json()?)?;
    Ok(Json(json!({ "data": templates::apply(&engine, &t).await? })))
}

#[laravel::query]
pub struct ExportParams {
    id: Option<String>,
}

/// `GET /admin/templates/export?id=my_project`: the project as a template, without secrets.
pub async fn templates_export(
    Authenticated(admin): Authenticated<Admin>,
    engine: Inject<Engine>,
    Query(q): Query<ExportParams>,
) -> laravel::Result<Json<Value>> {
    require_platform(&admin)?;
    let id = q.id.unwrap_or_else(|| "my_project".into());
    Ok(Json(json!({ "data": templates::export(&engine, &id).await? })))
}
