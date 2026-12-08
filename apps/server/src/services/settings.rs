//! System settings from the panel (`majan_settings`), laid over the install
//! profile. Reads go through a short cache, so every server and scheduler
//! process sees a change within a few seconds; the process that saves it
//! sees it at once.

use std::sync::{Arc, RwLock};
use std::time::{Duration, Instant};

use majan_core::settings::{self, Backups, Effective, ImagePreset, Retention, Security, Settings, TransformPolicy};

use super::engine::Engine;
use super::profile;
use crate::http::error;

const KEY: &str = "system";
const FRESH: Duration = Duration::from_secs(5);

type Cached = (Instant, Arc<Settings>);
static CACHE: RwLock<Option<Cached>> = RwLock::new(None);

/// The panel's changes (empty when nothing was changed).
pub async fn stored(engine: &Engine) -> laravel::Result<Arc<Settings>> {
    if let Some((at, s)) = CACHE.read().ok().and_then(|c| c.clone())
        && at.elapsed() < FRESH
    {
        return Ok(s);
    }
    let raw: Option<sqlx::types::Json<serde_json::Value>> =
        sqlx::query_scalar("SELECT value FROM majan_settings WHERE key = $1")
            .bind(KEY)
            .fetch_optional(engine.pool())
            .await
            .map_err(error::database)?;
    // A stored value this version cannot read is ignored rather than failing every request.
    let s: Arc<Settings> = Arc::new(raw.and_then(|j| serde_json::from_value(j.0).ok()).unwrap_or_default());
    remember(s.clone());
    Ok(s)
}

fn remember(s: Arc<Settings>) {
    if let Ok(mut c) = CACHE.write() {
        *c = Some((Instant::now(), s));
    }
}

/// The settings in force.
pub async fn effective(engine: &Engine) -> laravel::Result<Effective> {
    Ok(settings::effective(profile::load()?, &*stored(engine).await?))
}

/// Changes one part of the stored settings, reading them under a row lock
/// so a concurrent save of other settings is never undone.
pub async fn modify(engine: &Engine, by: i64, change: impl FnOnce(&mut Settings)) -> laravel::Result<Settings> {
    let mut tx = engine.pool().begin().await.map_err(error::database)?;
    sqlx::query("INSERT INTO majan_settings (key, value, updated_by, updated_at) VALUES ($1, '{}', $2, now()) ON CONFLICT (key) DO NOTHING")
        .bind(KEY)
        .bind(by)
        .execute(&mut *tx)
        .await
        .map_err(error::database)?;
    let raw: sqlx::types::Json<serde_json::Value> =
        sqlx::query_scalar("SELECT value FROM majan_settings WHERE key = $1 FOR UPDATE")
            .bind(KEY)
            .fetch_one(&mut *tx)
            .await
            .map_err(error::database)?;
    let mut s: Settings = serde_json::from_value(raw.0).unwrap_or_default();
    change(&mut s);
    sqlx::query("UPDATE majan_settings SET value = $2, updated_by = $3, updated_at = now() WHERE key = $1")
        .bind(KEY)
        .bind(sqlx::types::Json(&s))
        .bind(by)
        .execute(&mut *tx)
        .await
        .map_err(error::database)?;
    tx.commit().await.map_err(error::database)?;
    remember(Arc::new(s.clone()));
    Ok(s)
}

/// Replaces the content folders only.
pub async fn set_folders(engine: &Engine, folders: Vec<majan_core::nav::Folder>, by: i64) -> laravel::Result<Settings> {
    majan_core::nav::check(&folders).map_err(error::core)?;
    modify(engine, by, |s| s.content_folders = if folders.is_empty() { None } else { Some(folders) }).await
}

/// Replaces the panel text overrides only.
pub async fn set_ui_strings(engine: &Engine, strings: majan_core::ui_text::Strings, by: i64) -> laravel::Result<Settings> {
    let strings = majan_core::ui_text::tidy(strings);
    majan_core::ui_text::check(&strings).map_err(error::core)?;
    modify(engine, by, |s| s.ui_strings = if strings.is_empty() { None } else { Some(strings) }).await
}

fn env_num<T: std::str::FromStr>(key: &str) -> Option<T> {
    std::env::var(key).ok().and_then(|v| v.trim().parse().ok())
}

/// Security defaults from the environment (what applies when the panel
/// changed nothing).
pub fn security_defaults() -> Security {
    Security {
        admin_session_minutes: env_num("MAJAN_ADMIN_TOKEN_TTL").unwrap_or(120),
        app_session_minutes: env_num("MAJAN_APP_TOKEN_TTL").unwrap_or(10080),
        otp_signup: std::env::var("MAJAN_OTP_SIGNUP").map(|v| v != "false").unwrap_or(true),
        default_country_code: std::env::var("MAJAN_DEFAULT_COUNTRY_CODE").unwrap_or_else(|_| "966".into()),
        admin_password_min: settings::ADMIN_PASSWORD_MIN,
        app_password_min: settings::APP_PASSWORD_MIN,
        mcp_oauth: std::env::var("MAJAN_MCP_OAUTH").is_ok_and(|v| v == "true"),
        share_links: std::env::var("MAJAN_SHARE_LINKS").is_ok_and(|v| v == "true"),
        oidc_provider: std::env::var("MAJAN_OIDC_PROVIDER").is_ok_and(|v| v == "true"),
    }
}

/// The security settings in force.
pub async fn security(engine: &Engine) -> laravel::Result<Security> {
    Ok(settings::security(&security_defaults(), &*stored(engine).await?))
}

fn env_text(key: &str) -> Option<String> {
    std::env::var(key)
        .ok()
        .map(|v| v.trim().to_owned())
        .filter(|v| !v.is_empty())
}

/// Email sign-up and sign-in of app users in force.
pub async fn identity(engine: &Engine) -> laravel::Result<settings::Identity> {
    Ok(settings::identity(&*stored(engine).await?))
}

/// Storage in force: the profile's disks with the panel's choices on top.
pub async fn storage(engine: &Engine) -> laravel::Result<majan_core::storage::StorageConfig> {
    Ok(settings::storage(&profile::load()?.storage, &*stored(engine).await?))
}

/// Image transformation policy and presets in force.
pub async fn images(engine: &Engine) -> laravel::Result<(TransformPolicy, Vec<ImagePreset>)> {
    let s = stored(engine).await?;
    Ok((
        s.image_transforms.unwrap_or_default(),
        s.image_presets.clone().unwrap_or_default(),
    ))
}

/// Backup schedule from the environment (`MAJAN_BACKUP_AT`, `MAJAN_BACKUP_KEEP`).
pub fn backup_defaults() -> Backups {
    Backups {
        at: env_text("MAJAN_BACKUP_AT").filter(|t| settings::valid_time(t)),
        keep: env_num::<u16>("MAJAN_BACKUP_KEEP").filter(|n| *n > 0).unwrap_or(7),
        disk: env_text("MAJAN_BACKUP_DISK").filter(|d| d != "off"),
    }
}

/// Log retention from the environment: `MAJAN_ACTIVITY_DAYS`,
/// `MAJAN_REVISION_DAYS`, `MAJAN_FLOW_RUN_DAYS`. Unset or invalid keeps
/// everything, so nothing is deleted unless someone asked for it.
pub fn retention_defaults() -> Retention {
    let days = |k: &str| env_num::<u32>(k).filter(|d| settings::valid_retention(*d)).unwrap_or(0);
    Retention {
        activity_days: days("MAJAN_ACTIVITY_DAYS"),
        revision_days: days("MAJAN_REVISION_DAYS"),
        flow_run_days: days("MAJAN_FLOW_RUN_DAYS"),
    }
}

pub async fn retention(engine: &Engine) -> laravel::Result<Retention> {
    Ok(settings::retention(&retention_defaults(), &*stored(engine).await?))
}

pub async fn backups(engine: &Engine) -> laravel::Result<Backups> {
    Ok(settings::backups(&backup_defaults(), &*stored(engine).await?))
}

/// Sender of outgoing email in force (address, name); the mailer's own
/// defaults apply when neither the panel nor the environment sets one.
#[derive(Debug, Clone, serde::Serialize)]
pub struct MailFrom {
    pub address: Option<String>,
    pub name: Option<String>,
}

pub fn mail_defaults() -> MailFrom {
    MailFrom {
        address: env_text("MAIL_FROM_ADDRESS"),
        name: env_text("MAIL_FROM_NAME"),
    }
}

pub async fn mail_from(engine: &Engine) -> laravel::Result<MailFrom> {
    let s = stored(engine).await?;
    let d = mail_defaults();
    Ok(MailFrom {
        address: s.mail_from_address.clone().or(d.address),
        name: s.mail_from_name.clone().or(d.name),
    })
}
