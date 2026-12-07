//! `POST /api/v1/graphql` (app users and the public role) and
//! `POST /api/v1/admin/graphql` (panel). The schema each caller gets is built
//! from their own grants; see `services::graphql`.
use laravel::prelude::*;
use serde_json::{Value, json};

use super::items::{admin_principal, app_principal};
use crate::models::Admin;
use crate::services::engine::Engine;
use crate::services::graphql::{self, GraphqlRequest};

fn locale(request: &Request) -> Option<String> {
    request.header("content-language").map(str::to_owned)
}

pub async fn admin(
    Authenticated(who): Authenticated<Admin>,
    engine: Inject<Engine>,
    request: Request,
) -> laravel::Result<Json<Value>> {
    let body = GraphqlRequest::parse(request.json()?)?;
    let ip = Some(request.ip().to_string());
    Ok(Json(graphql::execute(&engine, admin_principal(&who), ip, locale(&request), body).await?))
}

pub async fn app(engine: Inject<Engine>, request: Request) -> laravel::Result<Json<Value>> {
    let principal = app_principal(&request).await?;
    let body = GraphqlRequest::parse(request.json()?)?;
    let ip = Some(request.ip().to_string());
    Ok(Json(graphql::execute(&engine, principal, ip, locale(&request), body).await?))
}

/// `GET /admin/graphql/schema`: the SDL the signed-in admin gets.
pub async fn admin_schema(Authenticated(who): Authenticated<Admin>, engine: Inject<Engine>) -> laravel::Result<Json<Value>> {
    Ok(Json(json!({ "data": { "sdl": graphql::sdl(&engine, admin_principal(&who)).await? } })))
}
