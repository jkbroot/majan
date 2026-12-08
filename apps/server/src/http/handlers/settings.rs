//! `/admin/settings`: system settings changed from the panel. Super admins only.
use laravel::prelude::*;
use majan_core::ports::{AuditEntry, AuditLog, SchemaRepository};
use majan_core::settings::{self, Settings, TransformPolicy};
use majan_core::storage::DiskDriver;
use serde_json::{Value, json};

use crate::http::error;
use crate::http::handlers::access::require_platform;
use crate::models::Admin;
use crate::services::engine::Engine;
use crate::services::{backup, profile, settings as stored};

/// What the panel shows: the changes, the values in force, the profile's
/// values (what "reset" returns to) and what only `majan.toml` changes.
async fn body(engine: &Engine) -> laravel::Result<Value> {
    let p = profile::load()?;
    let s = stored::stored(engine).await?;
    let disks: Vec<Value> = p
        .storage
        .disks
        .values()
        .map(|d| {
            let driver = match &d.driver {
                DiskDriver::Local { .. } => "local".to_owned(),
                DiskDriver::S3 { provider, .. } => serde_json::to_value(provider)
                    .ok()
                    .and_then(|v| v.as_str().map(str::to_owned))
                    .unwrap_or_default(),
            };
            json!({ "name": d.name, "driver": driver, "visibility": d.visibility })
        })
        .collect();
    let storage = stored::storage(engine).await?;
    let (policy, presets) = stored::images(engine).await?;
    let env = |k: &str| {
        std::env::var(k)
            .ok()
            .map(|v| v.trim().to_owned())
            .filter(|v| !v.is_empty())
    };
    Ok(json!({
        "settings": &*s,
        "effective": {
            "general": settings::effective(p, &s),
            "security": stored::security(engine).await?,
            "files": {
                "default_disk": storage.default_disk, "max_upload_bytes": storage.max_bytes,
                "signed_url_seconds": storage.signed_url_ttl_seconds, "upload_rules": storage.rules,
                "image_transforms": policy, "image_presets": presets,
            },
            "backups": stored::backups(engine).await?,
            "retention": stored::retention(engine).await?,
            "mail": stored::mail_from(engine).await?,
            "identity": stored::identity(engine).await?,
        },
        "defaults": {
            "general": { "project_name": p.project_name, "locales": p.locales, "default_locale": p.default_locale },
            "security": stored::security_defaults(),
            "files": {
                "default_disk": p.storage.default_disk, "max_upload_bytes": p.storage.max_bytes,
                "signed_url_seconds": p.storage.signed_url_ttl_seconds, "upload_rules": p.storage.rules,
                "image_transforms": TransformPolicy::default(), "image_presets": [],
            },
            "backups": stored::backup_defaults(),
            "retention": stored::retention_defaults(),
            "mail": stored::mail_defaults(),
            "identity": settings::identity(&Settings::default()),
        },
        "limits": {
            "admin_session_minutes": settings::ADMIN_SESSION_MINUTES, "app_session_minutes": settings::APP_SESSION_MINUTES,
            "admin_password_min": [settings::ADMIN_PASSWORD_MIN, settings::MAX_PASSWORD_MIN],
            "app_password_min": [settings::APP_PASSWORD_MIN, settings::MAX_PASSWORD_MIN],
            "upload_bytes": settings::UPLOAD_BYTES, "signed_url_seconds": settings::SIGNED_URL_SECONDS,
            "backup_keep": settings::BACKUP_KEEP, "retention_days": settings::RETENTION_DAYS,
        },
        // Changed only in majan.toml or the environment; never secrets.
        "fixed": {
            "features": p.features,
            "disks": disks,
            "mailer": env("MAIL_MAILER").unwrap_or_else(|| "log".into()),
            "sms_provider": env("SMS_PROVIDER").or_else(|| env("SMS_SENDER")).unwrap_or_else(|| "log".into()),
            "cors_origins": env("MAJAN_CORS_ORIGINS").map(|v| v.split(',').map(|o| o.trim().to_owned()).filter(|o| !o.is_empty()).collect::<Vec<_>>()).unwrap_or_default(),
            "api_rate_per_minute": env("MAJAN_API_RATE_PER_MINUTE").and_then(|v| v.parse::<u32>().ok()),
            "trusted_proxies": env("MAJAN_TRUSTED_PROXIES").is_some(),
            "backup_dir": backup::dir(),
        },
    }))
}

/// `GET /admin/settings`
pub async fn show(Authenticated(admin): Authenticated<Admin>, engine: Inject<Engine>) -> laravel::Result<Json<Value>> {
    require_platform(&admin)?;
    Ok(Json(json!({ "data": body(&engine).await? })))
}

/// `PUT /admin/settings` with the whole set of changes (omitted keys return
/// to the profile's values).
pub async fn update(
    Authenticated(admin): Authenticated<Admin>,
    engine: Inject<Engine>,
    request: Request,
) -> laravel::Result<Json<Value>> {
    require_platform(&admin)?;
    let raw: Value = request.json()?;
    let mut s: Settings = serde_json::from_value(raw).map_err(|e| laravel::abort_with(422, e.to_string()))?;
    let catalog = engine
        .list()
        .await
        .map_err(error::port)?
        .into_iter()
        .map(|c| (c.name.to_string(), c))
        .collect();
    settings::check(profile::load()?, &s, &catalog).map_err(error::core)?;
    if let Some(role) = &s.email_signup_role {
        let exists: bool = sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM majan_roles WHERE scope = 'app' AND name = $1)")
            .bind(role)
            .fetch_one(engine.pool())
            .await
            .map_err(error::database)?;
        if !exists {
            laravel::abort!(422, "settings: the sign-up role `{role}` is not an app role");
        }
    }
    // Folders and panel texts have their own routes; a settings form that
    // does not send them keeps the stored ones.
    let s = stored::modify(&engine, admin.id, move |cur| {
        if s.content_folders.is_none() {
            s.content_folders = cur.content_folders.take();
        }
        if s.ui_strings.is_none() {
            s.ui_strings = cur.ui_strings.take();
        }
        *cur = s;
    })
    .await?;
    let entry = AuditEntry {
        actor: format!("admin:{}", admin.id),
        action: "update".into(),
        collection: "majan_settings".into(),
        item: None,
        ip: Some(request.ip().to_string()),
        payload: serde_json::to_value(&s).ok(),
    };
    audit(&engine, entry).await;
    Ok(Json(json!({ "data": body(&engine).await? })))
}

/// `GET /admin/ui-strings`: the panel's text overrides, for every panel account.
pub async fn ui_strings(_: Authenticated<Admin>, engine: Inject<Engine>) -> laravel::Result<Json<Value>> {
    let s = stored::stored(&engine).await?;
    Ok(Json(json!({ "data": s.ui_strings.clone().unwrap_or_default() })))
}

/// `PUT /admin/ui-strings` `{data: {locale: {key: text}}}`: replaces them. Super admins only.
pub async fn save_ui_strings(
    Authenticated(admin): Authenticated<Admin>,
    engine: Inject<Engine>,
    request: Request,
) -> laravel::Result<Json<Value>> {
    require_platform(&admin)?;
    #[derive(serde::Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Body {
        data: majan_core::ui_text::Strings,
    }
    let body: Body = serde_json::from_value(request.json()?).map_err(|e| laravel::abort_with(422, e.to_string()))?;
    let s = stored::set_ui_strings(&engine, body.data, admin.id).await?;
    let entry = AuditEntry {
        actor: format!("admin:{}", admin.id),
        action: "update".into(),
        collection: "majan_settings".into(),
        item: None,
        ip: Some(request.ip().to_string()),
        payload: Some(json!({ "ui_strings": s.ui_strings })),
    };
    audit(&engine, entry).await;
    Ok(Json(json!({ "data": s.ui_strings.unwrap_or_default() })))
}

async fn audit(engine: &Engine, entry: AuditEntry) {
    if let Err(e) = engine.record(entry).await {
        tracing::error!(error = %e, "audit log write failed");
    }
}

/// `POST /admin/settings/mail-test`: sends a short email to the caller's own
/// address with the sender in force, so nobody else can be mailed from here.
pub async fn mail_test(Authenticated(admin): Authenticated<Admin>, request: Request) -> laravel::Result<Json<Value>> {
    require_platform(&admin)?;
    let name = crate::services::settings::effective(crate::services::engine::shared()?)
        .await?
        .project_name;
    let sent = crate::services::messaging::send_email(
        &json!(admin.email),
        &json!(format!("{name}: test email")),
        &json!(format!(
            "This test email was sent from the {name} settings by {}.",
            admin.email
        )),
    )
    .await
    .map_err(|e| laravel::abort_with(502, format!("the mailer failed: {e}")))?;
    tracing::info!(admin = admin.id, ip = %request.ip(), "test email sent");
    Ok(Json(json!({ "data": sent })))
}

/// `GET /admin/backups`: the database backups, newest first.
pub async fn backups(
    Authenticated(admin): Authenticated<Admin>,
    engine: Inject<Engine>,
) -> laravel::Result<Json<Value>> {
    require_platform(&admin)?;
    let (mut list, disk, error) = backup::catalog().await?;
    list.reverse();
    Ok(Json(json!({
        "data": list,
        "schedule": stored::backups(&engine).await?,
        "dir": backup::dir(),
        "offsite": { "disk": disk, "error": error },
    })))
}

/// `POST /admin/backups`: a backup now (restoring stays a console command).
pub async fn backup_now(
    Authenticated(admin): Authenticated<Admin>,
    engine: Inject<Engine>,
    request: Request,
) -> laravel::Result<(StatusCode, Json<Value>)> {
    require_platform(&admin)?;
    if let Some(name) = crate::services::branches::current() {
        laravel::abort!(403, "this server runs branch `{name}`; back up its parent instead");
    }
    let (b, offsite) = backup::create()
        .await
        .map_err(|e| laravel::abort_with(500, format!("backup failed: {e}")))?;
    audit(
        &engine,
        AuditEntry {
            actor: format!("admin:{}", admin.id),
            action: "backup".into(),
            collection: "majan_backups".into(),
            item: None,
            ip: Some(request.ip().to_string()),
            payload: Some(json!({ "name": b.name, "bytes": b.bytes, "offsite": offsite })),
        },
    )
    .await;
    Ok((
        StatusCode::CREATED,
        Json(json!({ "data": { "name": b.name, "bytes": b.bytes, "offsite": offsite } })),
    ))
}
