//! The panel assistant: `/admin/assistant/...` (rules in `services/assistant.rs`).
use laravel::prelude::*;
use serde_json::{Map, Value, json};

use super::items::admin_principal;
use crate::models::Admin;
use crate::services::assistant::{self, Page};
use crate::services::engine::Engine;

fn body_of(request: &Request, allowed: &[&str]) -> laravel::Result<Map<String, Value>> {
    let raw: Value = request.json()?;
    let Value::Object(body) = raw else {
        laravel::abort!(422, "send a JSON object");
    };
    if let Some(k) = body.keys().find(|k| !allowed.contains(&k.as_str())) {
        laravel::abort!(422, "unknown key `{k}`");
    }
    Ok(body)
}

fn name_of(body: &Map<String, Value>, key: &str) -> laravel::Result<Option<String>> {
    match body.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(s)) if !s.is_empty() && s.len() <= 64 => Ok(Some(s.clone())),
        Some(_) => laravel::abort!(422, "`{key}` must be a short name"),
    }
}

/// `POST /admin/assistant` with `{messages: [{role, text}], collection?, item?}`
pub async fn ask(
    Authenticated(who): Authenticated<Admin>,
    engine: Inject<Engine>,
    request: Request,
) -> laravel::Result<Json<Value>> {
    let body = body_of(&request, &["messages", "collection", "item"])?;
    let turns = majan_core::assistant::turns(body.get("messages").unwrap_or(&Value::Null))
        .map_err(|e| laravel::abort_with(422, e))?;
    let item = match body.get("item") {
        None | Some(Value::Null) => None,
        Some(v) => Some(
            v.as_i64()
                .filter(|n| *n > 0)
                .ok_or_else(|| laravel::abort_with(422, "`item` must be an id"))?,
        ),
    };
    let page = Page {
        collection: name_of(&body, "collection")?,
        item,
    };
    let ip = Some(request.ip().to_string());
    let platform = super::access::require_platform(&who).is_ok();
    Ok(Json(
        assistant::ask(&engine, admin_principal(&who), ip, turns, page, platform).await?,
    ))
}

/// `POST /admin/assistant/plans/{plan}/apply`
pub async fn apply(
    Authenticated(who): Authenticated<Admin>,
    engine: Inject<Engine>,
    Params(plan): Params<String>,
    request: Request,
) -> laravel::Result<Json<Value>> {
    let ip = Some(request.ip().to_string());
    let platform = super::access::require_platform(&who).is_ok();
    Ok(Json(
        assistant::apply(&engine, admin_principal(&who), ip, &plan, platform).await?,
    ))
}

/// `DELETE /admin/assistant/plans/{plan}`
pub async fn discard(
    Authenticated(who): Authenticated<Admin>,
    Params(plan): Params<String>,
) -> laravel::Result<Json<Value>> {
    assistant::discard(&admin_principal(&who), &plan).await?;
    Ok(Json(json!({ "discarded": true })))
}

/// `POST /admin/assistant/translate` with `{collection, values: {field: {locale: text}}}`
pub async fn translate(
    Authenticated(who): Authenticated<Admin>,
    engine: Inject<Engine>,
    request: Request,
) -> laravel::Result<Json<Value>> {
    let body = body_of(&request, &["collection", "values"])?;
    let collection =
        name_of(&body, "collection")?.ok_or_else(|| laravel::abort_with(422, "`collection` is required"))?;
    let values = match body.get("values") {
        Some(Value::Object(m)) if !m.is_empty() && m.len() <= 50 => m.clone(),
        _ => laravel::abort!(422, "`values` must be an object of up to 50 fields"),
    };
    Ok(Json(
        assistant::translate(&engine, admin_principal(&who), &collection, &values).await?,
    ))
}

/// `POST /admin/assistant/describe` with `{collection, field?}` (platform only)
pub async fn describe(
    Authenticated(who): Authenticated<Admin>,
    engine: Inject<Engine>,
    request: Request,
) -> laravel::Result<Json<Value>> {
    super::access::require_platform(&who)?;
    let body = body_of(&request, &["collection", "field"])?;
    let collection =
        name_of(&body, "collection")?.ok_or_else(|| laravel::abort_with(422, "`collection` is required"))?;
    let field = name_of(&body, "field")?;
    Ok(Json(
        assistant::describe(&engine, admin_principal(&who), &collection, field.as_deref()).await?,
    ))
}
