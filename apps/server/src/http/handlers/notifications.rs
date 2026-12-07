//! The signed-in admin's notifications (bell in the panel).
use laravel::prelude::*;
use serde_json::{Value, json};

use crate::models::Admin;
use crate::services::engine::Engine;
use crate::services::notifications;

#[laravel::query]
pub struct ListParams {
    limit: Option<i64>,
}

/// `GET /admin/notifications?limit=30`
pub async fn index(
    Authenticated(admin): Authenticated<Admin>,
    engine: Inject<Engine>,
    Query(q): Query<ListParams>,
) -> laravel::Result<Json<Value>> {
    Ok(Json(
        notifications::list(&engine, admin.id, q.limit.unwrap_or(30)).await?,
    ))
}

#[derive(serde::Deserialize, Default)]
struct ReadInput {
    #[serde(default)]
    ids: Vec<i64>,
}

/// `POST /admin/notifications/read` `{ids?}`: marks the admin's own notifications read (all when `ids` is empty).
pub async fn read(
    Authenticated(admin): Authenticated<Admin>,
    engine: Inject<Engine>,
    request: Request,
) -> laravel::Result<Json<Value>> {
    let raw: Value = request.json().unwrap_or(Value::Null);
    let input: ReadInput = if raw.is_null() {
        ReadInput::default()
    } else {
        serde_json::from_value(raw).map_err(|e| laravel::abort_with(422, e.to_string()))?
    };
    if input.ids.len() > 500 {
        laravel::abort!(422, "too many ids");
    }
    let updated = notifications::mark_read(&engine, admin.id, &input.ids).await?;
    Ok(Json(json!({ "updated": updated })))
}
