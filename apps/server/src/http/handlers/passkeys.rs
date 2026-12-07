//! Passkeys for app users (see `majan_core::webauthn`).
//!
//! Signed in: `POST /auth/passkeys/register/options`, `POST /auth/passkeys/register`,
//! `GET /auth/passkeys`, `DELETE /auth/passkeys/{id}`.
//! Signing in: `POST /auth/passkeys/login/options`, `POST /auth/passkeys/login`.
use laravel::prelude::*;
use serde_json::{Value, json};

use crate::models::User;
use crate::services::passkeys::{self, CredentialJson};
use crate::services::tenancy;

fn credential(request: &Request) -> laravel::Result<CredentialJson> {
    let raw: Value = request.json()?;
    serde_json::from_value(raw).map_err(|e| laravel::abort_with(422, e.to_string()))
}

pub async fn register_options(Authenticated(user): Authenticated<User>) -> laravel::Result<Json<Value>> {
    Ok(Json(json!({ "data": passkeys::register_options(&user).await? })))
}

pub async fn register(
    Authenticated(user): Authenticated<User>,
    request: Request,
) -> laravel::Result<(StatusCode, Json<Value>)> {
    let cred = credential(&request)?;
    Ok((
        StatusCode::CREATED,
        Json(json!({ "data": passkeys::register(&user, &cred).await? })),
    ))
}

pub async fn index(Authenticated(user): Authenticated<User>) -> laravel::Result<Json<Value>> {
    Ok(Json(passkeys::list(&user).await?))
}

pub async fn destroy(Authenticated(user): Authenticated<User>, Params(id): Params<i64>) -> laravel::Result<StatusCode> {
    passkeys::delete(&user, id).await?;
    Ok(StatusCode::NO_CONTENT)
}

pub async fn login_options() -> laravel::Result<Json<Value>> {
    Ok(Json(
        json!({ "data": passkeys::login_options(tenancy::app_tenant()?).await? }),
    ))
}

pub async fn login(request: Request) -> laravel::Result<Json<Value>> {
    let cred = credential(&request)?;
    let user = passkeys::login(&cred, tenancy::app_tenant()?).await?;
    super::app_auth::issue_for(&user, &request).await
}
