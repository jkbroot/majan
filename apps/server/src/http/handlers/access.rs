//! Access & policies management (super admins).
use laravel::prelude::*;
use serde_json::{Value, json};

use crate::models::Admin;
use crate::services::access::{self, PolicyInput, RoleInput};
use crate::services::engine::Engine;

/// Platform-wide configuration (data model, flows, endpoints, policies,
/// tenants): super admins without a tenant. Same as `require_super` in
/// single-tenant installs.
pub fn require_platform(admin: &Admin) -> laravel::Result<()> {
    crate::services::tenancy::require_platform(admin.super_admin, admin.tenant_id)
}

pub fn require_super(admin: &Admin) -> laravel::Result<()> {
    if !admin.super_admin {
        laravel::abort!(403, "only super admins can manage access");
    }
    Ok(())
}

fn parse<T: serde::de::DeserializeOwned>(request: &Request) -> laravel::Result<T> {
    let raw: Value = request.json()?;
    serde_json::from_value(raw).map_err(|e| laravel::abort_with(422, e.to_string()))
}

/// `GET /admin/access`: every policy (with rules and attached roles) and the roles of both scopes.
pub async fn index(Authenticated(admin): Authenticated<Admin>, engine: Inject<Engine>) -> laravel::Result<Json<Value>> {
    require_platform(&admin)?;
    let policies = access::load_policies(&engine).await?;
    let attached = access::policy_roles(&engine).await?;
    let list: Vec<PolicyInput> = policies
        .into_values()
        .map(|p| {
            let roles = attached.iter().filter(|(k, _)| *k == p.id).map(|(_, r)| r.clone()).collect();
            PolicyInput { policy: p, roles }
        })
        .collect();
    let panel: Vec<_> = access::load_roles(&engine, "panel").await?.into_values().collect();
    let app: Vec<_> = access::load_roles(&engine, "app").await?.into_values().collect();
    Ok(Json(json!({ "data": { "policies": list, "roles": { "panel": panel, "app": app } } })))
}

pub async fn save_policy(
    Authenticated(admin): Authenticated<Admin>,
    engine: Inject<Engine>,
    Params(key): Params<String>,
    request: Request,
) -> laravel::Result<StatusCode> {
    require_platform(&admin)?;
    let mut input: PolicyInput = parse(&request)?;
    input.policy.id = key;
    access::save_policy(&engine, &input).await?;
    Ok(StatusCode::NO_CONTENT)
}

pub async fn delete_policy(Authenticated(admin): Authenticated<Admin>, engine: Inject<Engine>, Params(key): Params<String>) -> laravel::Result<StatusCode> {
    require_platform(&admin)?;
    access::delete_policy(&engine, &key).await?;
    Ok(StatusCode::NO_CONTENT)
}

pub async fn save_role(Authenticated(admin): Authenticated<Admin>, engine: Inject<Engine>, request: Request) -> laravel::Result<StatusCode> {
    require_platform(&admin)?;
    let input: RoleInput = parse(&request)?;
    access::save_role(&engine, &input).await?;
    Ok(StatusCode::NO_CONTENT)
}

pub async fn delete_role(
    Authenticated(admin): Authenticated<Admin>,
    engine: Inject<Engine>,
    Params((scope, name)): Params<(String, String)>,
) -> laravel::Result<StatusCode> {
    require_platform(&admin)?;
    access::delete_role(&engine, &scope, &name).await?;
    Ok(StatusCode::NO_CONTENT)
}
