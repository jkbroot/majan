//! Tenants of a multi-tenant install (platform super admins only).
use majan_core::ddl::Planner;
use majan_core::ports::{AuditEntry, SchemaRepository};
use laravel::http::UploadedFile;
use laravel::prelude::*;
use serde_json::{Value, json};
use sqlx::{AssertSqlSafe, Row};

use super::access::require_platform;
use crate::models::Admin;
use crate::services::engine::Engine;
use crate::services::tenancy;

fn db(e: sqlx::Error) -> laravel::Error {
    crate::http::error::database(e)
}

fn require_shared() -> laravel::Result<()> {
    if !tenancy::shared() {
        laravel::abort!(422, "this install is single-tenant (set tenancy = \"shared_database\" or \"schema_per_tenant\" in majan.toml)");
    }
    Ok(())
}

/// `GET /admin/tenants`
pub async fn index(Authenticated(admin): Authenticated<Admin>, engine: Inject<Engine>) -> laravel::Result<Json<Value>> {
    require_platform(&admin)?;
    let row = sqlx::query(
        "SELECT COALESCE(json_agg(t ORDER BY t.id), '[]'::json) FROM (
           SELECT id, slug, name, active, created_at, domain, brand_name, brand_color,
             CASE WHEN logo_key IS NULL THEN NULL ELSE '/api/v1/branding/logo/' || logo_key END AS logo,
             (SELECT count(*) FROM users u WHERE u.tenant_id = majan_tenants.id) AS users,
             (SELECT count(*) FROM majan_admins a WHERE a.tenant_id = majan_tenants.id) AS admins
           FROM majan_tenants) t",
    )
    .fetch_one(engine.pool())
    .await
    .map_err(db)?;
    let data: sqlx::types::Json<Value> = row.try_get(0).map_err(db)?;
    let mode = if tenancy::per_schema() { "schema_per_tenant" } else if tenancy::shared() { "shared_database" } else { "single" };
    let domains = crate::services::profile::load()
        .is_ok_and(|p| p.tenant_resolution == majan_core::tenancy::TenantResolution::Subdomain);
    Ok(Json(
        json!({ "data": data.0, "shared": tenancy::shared(), "mode": mode, "custom_domains": tenancy::shared() && domains }),
    ))
}

#[derive(serde::Deserialize)]
struct NewTenant {
    slug: String,
    name: String,
}

fn valid_slug(slug: &str) -> bool {
    (2..=40).contains(&slug.len())
        && slug.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
        && !slug.starts_with('-')
        && !slug.ends_with('-')
}

/// `POST /admin/tenants` `{slug, name}`
pub async fn store(Authenticated(admin): Authenticated<Admin>, engine: Inject<Engine>, request: Request) -> laravel::Result<(StatusCode, Json<Value>)> {
    require_platform(&admin)?;
    require_shared()?;
    let raw: Value = request.json()?;
    let t: NewTenant = serde_json::from_value(raw).map_err(|e| laravel::abort_with(422, e.to_string()))?;
    let slug = t.slug.trim().to_lowercase();
    if !valid_slug(&slug) {
        laravel::abort!(422, "the slug needs 2-40 lowercase letters, digits or dashes");
    }
    if t.name.trim().is_empty() {
        laravel::abort!(422, "name is required");
    }
    // One transaction: a tenant never exists without its schema.
    let mut tx = engine.pool().begin().await.map_err(db)?;
    let id: i64 = sqlx::query_scalar("INSERT INTO majan_tenants (slug, name, active, created_at, updated_at) VALUES ($1, $2, true, now(), now()) RETURNING id")
        .bind(&slug)
        .bind(t.name.trim())
        .fetch_one(&mut *tx)
        .await
        .map_err(db)?;
    if tenancy::per_schema() {
        engine.create_tenant_schema(&mut tx, id).await.map_err(crate::http::error::port)?;
    }
    tx.commit().await.map_err(db)?;
    tenancy::forget();
    Ok((StatusCode::CREATED, Json(json!({ "data": { "id": id, "slug": slug } }))))
}

#[derive(serde::Deserialize)]
struct TenantPatch {
    name: Option<String>,
    active: Option<bool>,
}

/// `PATCH /admin/tenants/{id}` `{name?, active?}`: a disabled tenant answers 404 everywhere.
pub async fn update(Authenticated(admin): Authenticated<Admin>, engine: Inject<Engine>, Params(id): Params<i64>, request: Request) -> laravel::Result<StatusCode> {
    require_platform(&admin)?;
    let raw: Value = request.json()?;
    let p: TenantPatch = serde_json::from_value(raw).map_err(|e| laravel::abort_with(422, e.to_string()))?;
    let n = sqlx::query("UPDATE majan_tenants SET name = COALESCE($2, name), active = COALESCE($3, active), updated_at = now() WHERE id = $1")
        .bind(id)
        .bind(p.name.map(|n| n.trim().to_owned()).filter(|n| !n.is_empty()))
        .bind(p.active)
        .execute(engine.pool())
        .await
        .map_err(db)?
        .rows_affected();
    if n == 0 {
        laravel::abort!(404);
    }
    if p.active == Some(false) {
        // Sign out the tenant's people right away.
        sqlx::query("DELETE FROM majan_app_tokens WHERE user_id IN (SELECT id FROM users WHERE tenant_id = $1)").bind(id).execute(engine.pool()).await.map_err(db)?;
        sqlx::query("DELETE FROM majan_admin_tokens WHERE admin_id IN (SELECT id FROM majan_admins WHERE tenant_id = $1)").bind(id).execute(engine.pool()).await.map_err(db)?;
        sqlx::query("DELETE FROM majan_mcp_grants WHERE tenant_id = $1 OR admin_id IN (SELECT id FROM majan_admins WHERE tenant_id = $1)").bind(id).execute(engine.pool()).await.map_err(db)?;
    }
    tenancy::forget();
    Ok(StatusCode::NO_CONTENT)
}

/// `POST /admin/tenants/{id}/adopt`: converts tables created before tenancy
/// was turned on (adds `tenant_id`, gives existing rows and users to this
/// tenant, enables Row-Level Security). Safe to run again.
pub async fn adopt(Authenticated(admin): Authenticated<Admin>, engine: Inject<Engine>, Params(id): Params<i64>) -> laravel::Result<Json<Value>> {
    require_platform(&admin)?;
    require_shared()?;
    if tenancy::per_schema() {
        laravel::abort!(422, "adopting existing data is only available with tenancy = \"shared_database\"");
    }
    let exists: bool = sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM majan_tenants WHERE id = $1)").bind(id).fetch_one(engine.pool()).await.map_err(db)?;
    if !exists {
        laravel::abort!(404);
    }
    let collections = engine.list().await.map_err(crate::http::error::port)?;
    let catalog = collections.iter().map(|c| (c.name.to_string(), c.clone())).collect();
    let planner = Planner::new(&engine.dialect, &catalog, true);
    let mut tx = engine.pool().begin().await.map_err(db)?;
    for c in &collections {
        for statement in planner.tenant_retrofit_ddl(c.name.as_str(), id) {
            sqlx::query(AssertSqlSafe(statement)).execute(&mut *tx).await.map_err(db)?;
        }
    }
    let users = sqlx::query("UPDATE users SET tenant_id = $1 WHERE tenant_id IS NULL").bind(id).execute(&mut *tx).await.map_err(db)?.rows_affected();
    let files = sqlx::query("UPDATE majan_files SET tenant_id = $1 WHERE tenant_id IS NULL").bind(id).execute(&mut *tx).await.map_err(db)?.rows_affected();
    tx.commit().await.map_err(db)?;
    Ok(Json(json!({ "data": { "collections": collections.len(), "users": users, "files": files } })))
}

#[cfg(test)]
mod tests {
    #[test]
    fn slugs_are_strict() {
        for ok in ["acme", "shop-1", "a1"] {
            assert!(super::valid_slug(ok), "{ok}");
        }
        for bad in ["A", "-x", "x-", "a_b", "a.b", "a", "قهوة", &"a".repeat(41)] {
            assert!(!super::valid_slug(bad), "{bad}");
        }
    }
}

// ---- branding ------------------------------------------------------------------------

async fn audit(engine: &Engine, admin: &Admin, ip: Option<String>, tenant: i64, payload: Value) {
    audit_as(engine, admin, ip, tenant, "branding", payload).await;
}

async fn audit_as(engine: &Engine, admin: &Admin, ip: Option<String>, tenant: i64, action: &str, payload: Value) {
    let entry = AuditEntry {
        actor: format!("admin:{}", admin.id),
        action: action.into(),
        collection: "majan_tenants".into(),
        item: Some(tenant),
        ip,
        payload: Some(payload),
    };
    // Stamped with the tenant it is about, so its admin sees it.
    if let Err(e) = crate::services::engine::record_in(engine.pool(), entry, Some(tenant)).await {
        tracing::error!(error = %e, "audit log write failed");
    }
}

/// Branding is set by platform admins for any tenant, and by a tenant admin
/// for their own tenant only.
fn may_brand(admin: &Admin, id: i64) -> laravel::Result<()> {
    if require_platform(admin).is_ok() || (admin.super_admin && tenancy::shared() && admin.tenant_id == Some(id)) {
        return Ok(());
    }
    Err(laravel::abort_with(403, "only platform admins or this tenant's admins can change its branding"))
}

/// `PUT /admin/tenants/{id}/branding` `{name, color}` (`null` clears one).
pub async fn branding(
    Authenticated(admin): Authenticated<Admin>,
    engine: Inject<Engine>,
    Params(id): Params<i64>,
    request: Request,
) -> laravel::Result<StatusCode> {
    may_brand(&admin, id)?;
    let raw: Value = request.json()?;
    let Some(body) = raw.as_object() else {
        laravel::abort!(422, "send an object")
    };
    if let Some(k) = body.keys().find(|k| !["name", "color"].contains(&k.as_str())) {
        laravel::abort!(422, "unknown key `{k}`");
    }
    let text = |k: &str| match body.get(k) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(s)) if s.trim().is_empty() => Ok(None),
        Some(Value::String(s)) => Ok(Some(s.as_str())),
        Some(_) => Err(laravel::abort_with(422, format!("`{k}` must be text"))),
    };
    let name = text("name")?;
    let color = text("color")?;
    if name.is_some_and(|n| !majan_core::branding::valid_name(n)) {
        laravel::abort!(422, "the name needs 1 to 80 characters");
    }
    if color.is_some_and(|c| !majan_core::branding::valid_color(c)) {
        laravel::abort!(422, "the colour must be written #rrggbb");
    }
    if !crate::services::branding::set(&engine, id, name, color).await? {
        laravel::abort!(404);
    }
    audit(
        &engine,
        &admin,
        Some(request.ip().to_string()),
        id,
        json!({ "name": name, "color": color }),
    )
    .await;
    Ok(StatusCode::NO_CONTENT)
}

#[laravel::input]
#[validate(anyone)]
pub struct LogoUpload {
    #[validate(required)]
    file: UploadedFile,
}

/// `POST /admin/tenants/{id}/logo` (multipart `file`): PNG, JPEG or WebP,
/// recognised by its bytes, at most 256 KiB.
pub async fn logo_store(
    Authenticated(admin): Authenticated<Admin>,
    engine: Inject<Engine>,
    Params(id): Params<i64>,
    Valid(form): Valid<LogoUpload>,
) -> laravel::Result<Json<Value>> {
    may_brand(&admin, id)?;
    if form.file.size() > majan_core::branding::MAX_LOGO_BYTES as u64 {
        laravel::abort!(422, "the logo must be at most 256 KiB");
    }
    let bytes = form
        .file
        .bytes()
        .await
        .map_err(|e| laravel::Error::msg(e.to_string()))?;
    let Some(kind) = majan_core::branding::logo_type(&bytes) else {
        laravel::abort!(422, "the logo must be a PNG, JPEG or WebP image of at most 256 KiB");
    };
    let url = crate::services::branding::set_logo(&engine, id, Some((&bytes, kind))).await?.or_abort(404)?;
    audit(&engine, &admin, None, id, json!({ "logo": kind, "bytes": bytes.len() })).await;
    Ok(Json(json!({ "data": { "logo": url } })))
}

/// `DELETE /admin/tenants/{id}/logo`
pub async fn logo_destroy(
    Authenticated(admin): Authenticated<Admin>,
    engine: Inject<Engine>,
    Params(id): Params<i64>,
    request: Request,
) -> laravel::Result<StatusCode> {
    may_brand(&admin, id)?;
    crate::services::branding::set_logo(&engine, id, None).await?.or_abort(404)?;
    audit(
        &engine,
        &admin,
        Some(request.ip().to_string()),
        id,
        json!({ "logo": null }),
    )
    .await;
    Ok(StatusCode::NO_CONTENT)
}

/// `GET /admin/branding`: the branding of the tenant the admin works in.
/// `editable` (the raw fields) is added for an admin who may change it.
pub async fn current(Authenticated(admin): Authenticated<Admin>, engine: Inject<Engine>) -> laravel::Result<Json<Value>> {
    let tenant = tenancy::current_tenant();
    let editable = match tenant {
        Some(id) if may_brand(&admin, id).is_ok() => sqlx::query(
            "SELECT id, name, brand_name, brand_color, logo_key FROM majan_tenants WHERE id = $1",
        )
        .bind(id)
        .fetch_optional(engine.pool())
        .await
        .map_err(|e| laravel::Error::msg(e.to_string()))?
        .map(|r| {
            json!({
                "id": r.try_get::<i64, _>("id").unwrap_or(id),
                "name": r.try_get::<String, _>("name").unwrap_or_default(),
                "brand_name": r.try_get::<Option<String>, _>("brand_name").ok().flatten(),
                "brand_color": r.try_get::<Option<String>, _>("brand_color").ok().flatten(),
                "logo": r.try_get::<Option<String>, _>("logo_key").ok().flatten().map(|k| format!("/api/v1/branding/logo/{}", k.trim())),
            })
        }),
        _ => None,
    };
    Ok(Json(json!({
        "data": crate::services::branding::of(&engine, tenant).await?,
        "editable": editable,
    })))
}

/// `GET /branding/logo/{key}`: a tenant's logo. Public: the sign-in page
/// shows it. The key is random, so the address names no tenant. The security
/// headers middleware adds `default-src 'none'` to every response.
pub async fn logo_show(engine: Inject<Engine>, Params(key): Params<String>) -> laravel::Result<Response> {
    let (bytes, kind) = crate::services::branding::logo(&engine, &key).await?.or_abort(404)?;
    let kind = match kind.as_str() {
        "image/png" | "image/jpeg" | "image/webp" => kind,
        _ => laravel::abort!(404),
    };
    Ok((
        [
            ("content-type", kind),
            ("cache-control", "public, max-age=31536000, immutable".to_owned()),
            ("x-content-type-options", "nosniff".to_owned()),
        ],
        bytes,
    )
        .into_response())
}

// ---- custom domains -------------------------------------------------------------------

/// `PUT /admin/tenants/{id}/domain` `{domain}` (`null` removes it). Only with
/// `tenant_resolution = "subdomain"`: the domain then resolves to this
/// tenant like its subdomain does.
pub async fn domain(
    Authenticated(admin): Authenticated<Admin>,
    engine: Inject<Engine>,
    Params(id): Params<i64>,
    request: Request,
) -> laravel::Result<StatusCode> {
    require_platform(&admin)?;
    require_shared()?;
    let profile = crate::services::profile::load()?;
    if profile.tenant_resolution != majan_core::tenancy::TenantResolution::Subdomain {
        laravel::abort!(
            422,
            "custom domains need tenant_resolution = \"subdomain\" in majan.toml"
        );
    }
    let raw: Value = request.json()?;
    let Some(body) = raw.as_object() else {
        laravel::abort!(422, "send an object")
    };
    if let Some(k) = body.keys().find(|k| k.as_str() != "domain") {
        laravel::abort!(422, "unknown key `{k}`");
    }
    let domain = match body.get("domain") {
        None | Some(Value::Null) => None,
        Some(Value::String(d)) if d.trim().is_empty() => None,
        Some(Value::String(d)) => {
            let app_url = laravel::config::config().app.url.clone();
            let app_host = majan_core::tenancy::host_of_url(&app_url);
            let base = profile.base_domain.clone().unwrap_or_default();
            Some(majan_core::tenancy::normalize_domain(d, app_host, &base).map_err(|m| laravel::abort_with(422, m))?)
        }
        Some(_) => laravel::abort!(422, "`domain` must be text"),
    };
    let done = sqlx::query("UPDATE majan_tenants SET domain = $2, updated_at = now() WHERE id = $1")
        .bind(id)
        .bind(&domain)
        .execute(engine.pool())
        .await;
    let done = match done {
        Err(sqlx::Error::Database(e)) if e.code().as_deref() == Some("23505") => {
            laravel::abort!(409, "another tenant already uses this domain")
        }
        other => other.map_err(db)?,
    };
    if done.rows_affected() == 0 {
        laravel::abort!(404);
    }
    tenancy::forget();
    audit_as(
        &engine,
        &admin,
        Some(request.ip().to_string()),
        id,
        "domain",
        json!({ "domain": domain }),
    )
    .await;
    Ok(StatusCode::NO_CONTENT)
}

#[laravel::query]
pub struct TlsAsk {
    domain: Option<String>,
}

/// `GET /internal/tls-ask?domain=`: 200 when the domain belongs to an active
/// tenant, so Caddy may get a certificate for it (on-demand TLS); 404
/// otherwise. Caddy calls the server directly; the public proxy does not
/// route `/internal`.
pub async fn tls_ask(Query(q): Query<TlsAsk>) -> StatusCode {
    match q.domain {
        Some(d) if tenancy::tls_allowed(&d).await => StatusCode::OK,
        _ => StatusCode::NOT_FOUND,
    }
}
