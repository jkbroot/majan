//! System settings changed from the panel, stored in the database and laid
//! over the install profile (`majan.toml`). Only settings that are safe to
//! change on a running install live here; storage disks, the mailer
//! and every secret stay in the profile and the environment.
//!
//! Content languages: every translatable field stores one value per locale
//! in a `jsonb` object, so adding a locale needs no schema change. Removing
//! one keeps the stored values (reads with `?locale=*` still return them)
//! but refuses new writes in it; a locale that a field requires or is
//! limited to cannot be removed.
//!
//! Security: session lifetimes apply to sessions started after the change;
//! password lengths can only be raised above the built-in minimums.

use serde::{Deserialize, Serialize};

use crate::ddl::Catalog;
use crate::error::{CoreError, CoreResult};
use crate::image::{Fit, Format, Transform, TransformParams};
use crate::install::InstallProfile;
use crate::schema::Collection;
use crate::storage::{FolderRule, StorageConfig};

pub const MAX_LOCALES: usize = 20;
pub const MAX_PROJECT_NAME: usize = 100;

/// What the panel changed; `None` keeps the profile's value.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Settings {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project_name: Option<String>,
    /// Content locales, in fallback order after the default.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub locales: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default_locale: Option<String>,
    /// Minutes a panel session lasts.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub admin_session_minutes: Option<u32>,
    /// Minutes an app session lasts.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub app_session_minutes: Option<u32>,
    /// Whether a code sent to an unknown phone number creates an account.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub otp_signup: Option<bool>,
    /// Calling code added to local phone numbers (`966`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default_country_code: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub admin_password_min: Option<u16>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub app_password_min: Option<u16>,
    /// Whether MCP clients may connect with OAuth (an admin consents in the panel).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mcp_oauth: Option<bool>,
    /// Whether panel admins may make public share links to items.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub share_links: Option<bool>,
    /// Whether other apps may sign their users in with this install (OIDC).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub oidc_provider: Option<bool>,
    /// Disk for uploads no folder rule matches (one of the profile's disks).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default_disk: Option<String>,
    /// Upload cap for every file, in bytes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_upload_bytes: Option<u64>,
    /// Lifetime of signed links to private files.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub signed_url_seconds: Option<u32>,
    /// Folder rules, replacing the profile's.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub upload_rules: Option<Vec<FolderRule>>,
    /// Which image transformations `/assets/{id}` performs.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub image_transforms: Option<TransformPolicy>,
    /// Named transformations (`/assets/{id}?key=thumb`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub image_presets: Option<Vec<ImagePreset>>,
    /// Daily backup time `HH:MM` (UTC), or `off`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub backup_at: Option<String>,
    /// How many backups are kept.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub backup_keep: Option<u16>,
    /// Private disk that receives a copy of each backup, or `off`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub backup_disk: Option<String>,
    /// Days the activity log is kept (0 keeps it all).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub activity_days: Option<u32>,
    /// Days item revisions are kept (0 keeps them all).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub revision_days: Option<u32>,
    /// Days finished flow runs (with their payloads) are kept (0 keeps them all).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub flow_run_days: Option<u32>,
    /// Sender of outgoing email; the mailer and its credentials stay in the environment.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mail_from_address: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mail_from_name: Option<String>,
    /// Whether app users may sign up with an email address and password.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub email_signup: Option<bool>,
    /// App role given to users who sign up by email (never `public`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub email_signup_role: Option<String>,
    /// Email domains allowed to sign up; empty allows any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub email_signup_domains: Option<Vec<String>>,
    /// Whether app users may sign in with a code or link sent by email.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub email_code_login: Option<bool>,
    /// Where links in sign-in emails may point (exact URLs, like OAuth redirect URIs).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub auth_redirect_urls: Option<Vec<String>>,
    /// Folders of the content sidebar (`majan_core::nav`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub content_folders: Option<Vec<crate::nav::Folder>>,
    /// Panel text overrides per language (`majan_core::ui_text`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ui_strings: Option<crate::ui_text::Strings>,
}

/// What `/assets/{id}` may produce. The panel's own thumbnail sizes are
/// always allowed, so the file library keeps working.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TransformPolicy {
    /// Any valid transformation.
    #[default]
    All,
    /// Only named presets.
    Presets,
    /// Originals only.
    None,
}

/// A named image transformation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ImagePreset {
    pub key: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub width: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub height: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fit: Option<Fit>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub format: Option<Format>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub quality: Option<u8>,
}

impl ImagePreset {
    pub fn params(&self) -> TransformParams {
        TransformParams {
            width: self.width,
            height: self.height,
            fit: self.fit,
            format: self.format,
            quality: self.quality,
        }
    }
}

pub const MAX_PRESETS: usize = 50;
pub const MAX_RULES: usize = 100;
/// Thumbnail sides the panel asks for (`file-thumb.tsx`).
pub const PANEL_THUMB_SIDES: &[u32] = &[160, 320, 480, 1200, 2400];
/// Bounds of the upload caps. Files above `UPLOAD_LIMIT_MB` only arrive
/// through resumable uploads (`majan_core::resumable`).
pub const UPLOAD_BYTES: (u64, u64) = (1024, 5 * 1024 * 1024 * 1024);
/// Request limit of the single-request (multipart) upload routes.
pub const UPLOAD_LIMIT_MB: u64 = 50;
pub const SIGNED_URL_SECONDS: (u32, u32) = (30, 7 * 24 * 3600);
pub const BACKUP_KEEP: (u16, u16) = (1, 365);
/// Days a retention may be set to; 0 (keep everything) is also accepted.
pub const RETENTION_DAYS: (u32, u32) = (7, 3_650);

/// Whether a transformation may run under the policy: presets are resolved
/// by the caller; free parameters are allowed under `all`, and otherwise only
/// when they ask for one of the panel's thumbnails.
pub fn transform_allowed(policy: TransformPolicy, t: &Transform, source: Format) -> bool {
    if policy == TransformPolicy::All {
        return true;
    }
    t.width.is_some_and(|w| PANEL_THUMB_SIDES.contains(&w))
        && t.height.is_none_or(|h| Some(h) == t.width)
        && t.format == source
        && t.quality == 80
}

/// Storage in force: the profile's disks with the panel's choices on top.
pub fn storage(p: &StorageConfig, s: &Settings) -> StorageConfig {
    let mut out = p.clone();
    if let Some(d) = &s.default_disk {
        out.default_disk = d.clone();
    }
    if let Some(n) = s.max_upload_bytes {
        out.max_bytes = n;
    }
    if let Some(n) = s.signed_url_seconds {
        out.signed_url_ttl_seconds = n;
    }
    if let Some(r) = &s.upload_rules {
        out.rules = r.clone();
    }
    out
}

/// Backup schedule in force, given the environment's defaults.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Backups {
    /// `HH:MM` UTC, or `None` when daily backups are off.
    pub at: Option<String>,
    pub keep: u16,
    /// Disk that receives a copy of each backup; `None` keeps them local only.
    pub disk: Option<String>,
}

pub fn backups(defaults: &Backups, s: &Settings) -> Backups {
    Backups {
        at: match s.backup_at.as_deref() {
            Some("off") => None,
            Some(t) => Some(t.to_owned()),
            None => defaults.at.clone(),
        },
        keep: s.backup_keep.unwrap_or(defaults.keep),
        disk: match s.backup_disk.as_deref() {
            Some("off") => None,
            Some(d) => Some(d.to_owned()),
            None => defaults.disk.clone(),
        },
    }
}

/// How long logs are kept, in days; 0 keeps everything.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize)]
pub struct Retention {
    pub activity_days: u32,
    pub revision_days: u32,
    pub flow_run_days: u32,
}

pub fn retention(defaults: &Retention, s: &Settings) -> Retention {
    Retention {
        activity_days: s.activity_days.unwrap_or(defaults.activity_days),
        revision_days: s.revision_days.unwrap_or(defaults.revision_days),
        flow_run_days: s.flow_run_days.unwrap_or(defaults.flow_run_days),
    }
}

/// A retention in days: 0, or within [`RETENTION_DAYS`].
pub fn valid_retention(days: u32) -> bool {
    days == 0 || (RETENTION_DAYS.0..=RETENTION_DAYS.1).contains(&days)
}

/// `HH:MM`, 24-hour.
pub fn valid_time(t: &str) -> bool {
    matches!(t.split_once(':'), Some((h, m)) if h.len() == 2 && m.len() == 2
        && h.parse::<u8>().is_ok_and(|h| h < 24) && m.parse::<u8>().is_ok_and(|m| m < 60))
}

/// A plain address: one `@`, no spaces or control characters.
pub fn valid_email(a: &str) -> bool {
    let Some((user, host)) = a.split_once('@') else {
        return false;
    };
    (3..=254).contains(&a.len())
        && !user.is_empty()
        && host.contains('.')
        && !host.starts_with('.')
        && !host.ends_with('.')
        && !host.contains('@')
        && a.chars()
            .all(|c| !c.is_whitespace() && !c.is_control() && !matches!(c, '<' | '>' | '"' | ',' | ';'))
}

fn valid_preset_key(k: &str) -> bool {
    (1..=40).contains(&k.len())
        && k.bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-' || b == b'_')
}

fn valid_folder(f: &str) -> bool {
    (1..=100).contains(&f.len())
        && !f.starts_with('/')
        && !f.split('/').any(|p| p == "..")
        && f.bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'/' | b'-' | b'_'))
}

/// `image/png`, `image/*` or `application/pdf`.
fn valid_mime(m: &str) -> bool {
    let Some((t, sub)) = m.split_once('/') else {
        return false;
    };
    let part = |p: &str| {
        !p.is_empty()
            && p.bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'+' | b'.'))
    };
    part(t) && (sub == "*" || part(sub)) && m.len() <= 100
}

/// Security settings in force. The server fills the defaults from the
/// environment; [`security`] lays the panel's changes over them.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Security {
    pub admin_session_minutes: u32,
    pub app_session_minutes: u32,
    pub otp_signup: bool,
    pub default_country_code: String,
    pub admin_password_min: u16,
    pub app_password_min: u16,
    pub mcp_oauth: bool,
    pub share_links: bool,
    pub oidc_provider: bool,
}

/// Bounds of the security settings.
pub const ADMIN_SESSION_MINUTES: (u32, u32) = (5, 30 * 24 * 60);
pub const APP_SESSION_MINUTES: (u32, u32) = (5, 365 * 24 * 60);
/// Built-in password minimums, which settings may only raise.
pub const ADMIN_PASSWORD_MIN: u16 = 12;
pub const APP_PASSWORD_MIN: u16 = 8;
pub const MAX_PASSWORD_MIN: u16 = 64;

pub fn security(defaults: &Security, s: &Settings) -> Security {
    Security {
        admin_session_minutes: s.admin_session_minutes.unwrap_or(defaults.admin_session_minutes),
        app_session_minutes: s.app_session_minutes.unwrap_or(defaults.app_session_minutes),
        otp_signup: s.otp_signup.unwrap_or(defaults.otp_signup),
        default_country_code: s
            .default_country_code
            .clone()
            .unwrap_or_else(|| defaults.default_country_code.clone()),
        // Never below the built-in minimums, whatever is stored.
        admin_password_min: s
            .admin_password_min
            .unwrap_or(defaults.admin_password_min)
            .max(ADMIN_PASSWORD_MIN),
        app_password_min: s
            .app_password_min
            .unwrap_or(defaults.app_password_min)
            .max(APP_PASSWORD_MIN),
        mcp_oauth: s.mcp_oauth.unwrap_or(defaults.mcp_oauth),
        share_links: s.share_links.unwrap_or(defaults.share_links),
        oidc_provider: s.oidc_provider.unwrap_or(defaults.oidc_provider),
    }
}

/// A calling code: 1 to 4 digits, no `+`.
pub fn valid_country_code(code: &str) -> bool {
    (1..=4).contains(&code.len()) && code.bytes().all(|b| b.is_ascii_digit()) && !code.starts_with('0')
}

/// The settings in force: the profile with the panel's changes on top.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Effective {
    pub project_name: String,
    pub locales: Vec<String>,
    pub default_locale: String,
}

pub fn effective(p: &InstallProfile, s: &Settings) -> Effective {
    let locales = s.locales.clone().unwrap_or_else(|| p.locales.clone());
    // A default that is no longer listed falls back to the first locale.
    let default_locale = s
        .default_locale
        .clone()
        .filter(|d| locales.contains(d))
        .or_else(|| locales.contains(&p.default_locale).then(|| p.default_locale.clone()))
        .or_else(|| locales.first().cloned())
        .unwrap_or_else(|| p.default_locale.clone());
    Effective {
        project_name: s.project_name.clone().unwrap_or_else(|| p.project_name.clone()),
        locales,
        default_locale,
    }
}

/// Email sign-up and sign-in of app users in force.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Identity {
    pub email_signup: bool,
    pub signup_role: String,
    pub signup_domains: Vec<String>,
    pub email_code_login: bool,
    pub redirect_urls: Vec<String>,
}

pub const DEFAULT_SIGNUP_ROLE: &str = "customer";
pub const MAX_SIGNUP_DOMAINS: usize = 100;
pub const MAX_REDIRECT_URLS: usize = 20;

/// Both sign-up and email codes are off until the panel turns them on.
pub fn identity(s: &Settings) -> Identity {
    Identity {
        email_signup: s.email_signup.unwrap_or(false),
        signup_role: s
            .email_signup_role
            .clone()
            .unwrap_or_else(|| DEFAULT_SIGNUP_ROLE.into()),
        signup_domains: s.email_signup_domains.clone().unwrap_or_default(),
        email_code_login: s.email_code_login.unwrap_or(false),
        redirect_urls: s.auth_redirect_urls.clone().unwrap_or_default(),
    }
}

/// A domain name in lower case: labels of letters, digits and hyphens.
pub fn valid_domain(d: &str) -> bool {
    (3..=253).contains(&d.len())
        && d.contains('.')
        && d.split('.').all(|l| {
            (1..=63).contains(&l.len())
                && !l.starts_with('-')
                && !l.ends_with('-')
                && l.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
        })
}

/// A redirect for links in emails: an absolute URL without a fragment, and
/// never a script or data scheme.
pub fn valid_redirect(r: &str) -> bool {
    let Ok(u) = url::Url::parse(r) else {
        return false;
    };
    r.len() <= 500
        && u.fragment().is_none()
        && !matches!(u.scheme(), "javascript" | "data" | "vbscript" | "file" | "blob")
        && (!matches!(u.scheme(), "http" | "https") || u.host_str().is_some())
}

fn check_identity(s: &Settings) -> CoreResult<()> {
    if let Some(r) = &s.email_signup_role {
        let ok = (1..=64).contains(&r.len())
            && r.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_' || b == b'-');
        if !ok || r == "public" {
            return Err(bad(format!("`{r}` cannot be the sign-up role")));
        }
    }
    if let Some(ds) = &s.email_signup_domains {
        if ds.len() > MAX_SIGNUP_DOMAINS {
            return Err(bad(format!("list at most {MAX_SIGNUP_DOMAINS} sign-up domains")));
        }
        for (i, d) in ds.iter().enumerate() {
            if !valid_domain(d) {
                return Err(bad(format!("`{d}` is not a domain in lower case, like example.com")));
            }
            if ds[..i].contains(d) {
                return Err(bad(format!("`{d}` is listed twice")));
            }
        }
    }
    if let Some(rs) = &s.auth_redirect_urls {
        if rs.len() > MAX_REDIRECT_URLS {
            return Err(bad(format!("list at most {MAX_REDIRECT_URLS} redirect URLs")));
        }
        for (i, r) in rs.iter().enumerate() {
            if !valid_redirect(r) {
                return Err(bad(format!(
                    "`{r}` is not a redirect URL (absolute, no #fragment, no script scheme)"
                )));
            }
            if rs[..i].contains(r) {
                return Err(bad(format!("`{r}` is listed twice")));
            }
        }
    }
    Ok(())
}

fn bad(msg: String) -> CoreError {
    CoreError::InvalidConfig(format!("settings: {msg}"))
}

/// A language tag: a primary language of 2-3 letters, then up to two
/// subtags (`ar`, `en`, `zh-Hans`, `pt-BR`, `sr-Latn-RS`).
pub fn valid_locale(code: &str) -> bool {
    let mut parts = code.split('-');
    let primary = parts.next().unwrap_or_default();
    let primary_ok = (2..=3).contains(&primary.len()) && primary.bytes().all(|b| b.is_ascii_lowercase());
    let rest: Vec<&str> = parts.collect();
    primary_ok
        && rest.len() <= 2
        && rest
            .iter()
            .all(|p| (2..=8).contains(&p.len()) && p.bytes().all(|b| b.is_ascii_alphanumeric()))
}

/// Languages written right to left (by primary language, or an Arabic or
/// Hebrew script subtag).
pub fn is_rtl(code: &str) -> bool {
    const RTL: &[&str] = &[
        "ar", "fa", "ur", "he", "ps", "sd", "ug", "yi", "dv", "ckb", "syr", "arc",
    ];
    let mut parts = code.split('-');
    let primary = parts.next().unwrap_or_default();
    let script = parts.next().unwrap_or_default();
    if script.eq_ignore_ascii_case("Latn") || script.eq_ignore_ascii_case("Cyrl") {
        return false;
    }
    RTL.contains(&primary) || script.eq_ignore_ascii_case("Arab") || script.eq_ignore_ascii_case("Hebr")
}

/// Checks the panel's changes against the profile and the data model.
pub fn check(p: &InstallProfile, s: &Settings, catalog: &Catalog) -> CoreResult<()> {
    if let Some(f) = &s.content_folders {
        crate::nav::check(f)?;
    }
    if let Some(u) = &s.ui_strings {
        crate::ui_text::check(u)?;
    }
    if let Some(name) = &s.project_name {
        let n = name.trim().chars().count();
        if n == 0 || n > MAX_PROJECT_NAME || name.trim() != name {
            return Err(bad(format!(
                "the project name must have 1 to {MAX_PROJECT_NAME} characters"
            )));
        }
    }
    if let Some(locales) = &s.locales {
        if locales.is_empty() || locales.len() > MAX_LOCALES {
            return Err(bad(format!("list 1 to {MAX_LOCALES} content languages")));
        }
        for (i, l) in locales.iter().enumerate() {
            if !valid_locale(l) {
                return Err(bad(format!(
                    "`{l}` is not a language code (for example `fr` or `pt-BR`)"
                )));
            }
            if locales[..i].contains(l) {
                return Err(bad(format!("`{l}` is listed twice")));
            }
        }
    }
    let within = |v: Option<u32>, (lo, hi): (u32, u32), what: &str| match v {
        Some(n) if n < lo || n > hi => Err(bad(format!("{what} must be {lo} to {hi} minutes"))),
        _ => Ok(()),
    };
    within(s.admin_session_minutes, ADMIN_SESSION_MINUTES, "the panel session")?;
    within(s.app_session_minutes, APP_SESSION_MINUTES, "the app session")?;
    if s.default_country_code
        .as_deref()
        .is_some_and(|c| !valid_country_code(c))
    {
        return Err(bad("the country code must be 1 to 4 digits, like 966".into()));
    }
    for (v, lo, what) in [
        (s.admin_password_min, ADMIN_PASSWORD_MIN, "panel"),
        (s.app_password_min, APP_PASSWORD_MIN, "app"),
    ] {
        if v.is_some_and(|n| n < lo || n > MAX_PASSWORD_MIN) {
            return Err(bad(format!(
                "{what} passwords need {lo} to {MAX_PASSWORD_MIN} characters at least"
            )));
        }
    }
    check_files(p, s)?;
    if let Some(t) = s.backup_at.as_deref().filter(|t| *t != "off" && !valid_time(t)) {
        return Err(bad(format!("`{t}` is not a time: use HH:MM (UTC) or off")));
    }
    if s.backup_keep.is_some_and(|n| n < BACKUP_KEEP.0 || n > BACKUP_KEEP.1) {
        return Err(bad(format!("keep {} to {} backups", BACKUP_KEEP.0, BACKUP_KEEP.1)));
    }
    for (days, what) in [
        (s.activity_days, "activity log"),
        (s.revision_days, "revisions"),
        (s.flow_run_days, "flow runs"),
    ] {
        if days.is_some_and(|d| !valid_retention(d)) {
            return Err(bad(format!(
                "keep the {what} 0 (always) or {} to {} days",
                RETENTION_DAYS.0, RETENTION_DAYS.1
            )));
        }
    }
    if let Some(d) = s.backup_disk.as_deref().filter(|d| *d != "off") {
        crate::backup::check_disk(&p.storage, d).map_err(|e| bad(e.to_string()))?;
    }
    if s.mail_from_address.as_deref().is_some_and(|a| !valid_email(a)) {
        return Err(bad("the sender is not an email address".into()));
    }
    if let Some(n) = &s.mail_from_name {
        if n.trim().is_empty()
            || n.chars().count() > 100
            || n.chars().any(|c| c.is_control() || matches!(c, '<' | '>' | '"'))
        {
            return Err(bad(
                "the sender name must have 1 to 100 characters, without < > or quotes".into(),
            ));
        }
    }
    check_identity(s)?;
    let eff = effective(p, s);
    if let Some(d) = &s.default_locale {
        if !eff.locales.contains(d) {
            return Err(bad(format!(
                "the default language `{d}` must be one of the content languages"
            )));
        }
    }
    // Fields that require a language, or are limited to one, keep it listed.
    translations_fit(&eff.locales, catalog.values())
}

fn check_files(p: &InstallProfile, s: &Settings) -> CoreResult<()> {
    if s.max_upload_bytes
        .is_some_and(|n| n < UPLOAD_BYTES.0 || n > UPLOAD_BYTES.1)
    {
        return Err(bad("the upload cap must be 1 KB to 5 GB".into()));
    }
    if s.signed_url_seconds
        .is_some_and(|n| n < SIGNED_URL_SECONDS.0 || n > SIGNED_URL_SECONDS.1)
    {
        return Err(bad("signed links must last 30 seconds to 7 days".into()));
    }
    if let Some(rules) = &s.upload_rules {
        if rules.len() > MAX_RULES {
            return Err(bad(format!("at most {MAX_RULES} folder rules")));
        }
        for (i, r) in rules.iter().enumerate() {
            if !valid_folder(&r.folder) {
                return Err(bad(format!(
                    "`{}` is not a folder: lowercase letters, digits, - _ and /",
                    r.folder
                )));
            }
            if rules[..i].iter().any(|o| o.folder == r.folder) {
                return Err(bad(format!("folder `{}` has two rules", r.folder)));
            }
            if let Some(t) = r.allowed_types.iter().find(|t| !valid_mime(t)) {
                return Err(bad(format!(
                    "`{t}` is not a file type such as image/* or application/pdf"
                )));
            }
            if r.max_bytes.is_some_and(|n| n < UPLOAD_BYTES.0 || n > UPLOAD_BYTES.1) {
                return Err(bad(format!("the cap of `{}` must be 1 KB to 5 GB", r.folder)));
            }
        }
    }
    // Disks, and rules against them, are checked like the profile's.
    let st = storage(&p.storage, s);
    st.validate().map_err(|e| bad(e.to_string()))?;
    // The global cap is a ceiling: a folder can only lower it.
    if let Some(r) = st.rules.iter().find(|r| r.max_bytes.is_some_and(|n| n > st.max_bytes)) {
        return Err(bad(format!("the cap of `{}` is above the largest file allowed overall", r.folder)));
    }
    if let Some(presets) = &s.image_presets {
        if presets.len() > MAX_PRESETS {
            return Err(bad(format!("at most {MAX_PRESETS} image presets")));
        }
        for (i, pr) in presets.iter().enumerate() {
            if !valid_preset_key(&pr.key) {
                return Err(bad(format!(
                    "`{}` is not a preset key: lowercase letters, digits, - and _",
                    pr.key
                )));
            }
            if presets[..i].iter().any(|o| o.key == pr.key) {
                return Err(bad(format!("preset `{}` is listed twice", pr.key)));
            }
            // Checked against a JPEG source: every preset must be a valid transformation.
            match Transform::parse(&pr.params(), "image/jpeg") {
                Ok(Some(_)) => {}
                Ok(None) => return Err(bad(format!("preset `{}` changes nothing", pr.key))),
                Err(e) => return Err(bad(format!("preset `{}`: {e}", pr.key))),
            }
        }
    }
    Ok(())
}

/// Fields may only require, or be limited to, content languages.
pub fn translations_fit<'a>(
    locales: &[String],
    collections: impl IntoIterator<Item = &'a Collection>,
) -> CoreResult<()> {
    let mut blocked: Vec<String> = Vec::new();
    for c in collections {
        for f in &c.fields {
            let Some(spec) = &f.translations else { continue };
            for l in spec.required.iter().chain(&spec.only) {
                if !locales.contains(l) {
                    blocked.push(format!("`{l}` ({}.{})", c.name.as_str(), f.name.as_str()));
                }
            }
        }
    }
    if !blocked.is_empty() {
        blocked.dedup();
        return Err(bad(format!(
            "these languages are not content languages, but fields require them: {}",
            blocked.join(", ")
        )));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn profile() -> InstallProfile {
        toml_like(json!({"project_name": "Majan", "locales": ["ar", "en"], "default_locale": "ar"}))
    }

    fn toml_like(v: serde_json::Value) -> InstallProfile {
        serde_json::from_value(v).unwrap()
    }

    fn catalog() -> Catalog {
        let c: crate::schema::Collection = serde_json::from_value(json!({
            "name": "posts",
            "fields": [{"name": "title", "type": "string", "translations": {"required": ["ar"]}}]
        }))
        .unwrap();
        [("posts".to_owned(), c)].into()
    }

    fn with(v: serde_json::Value) -> Settings {
        serde_json::from_value(v).unwrap()
    }

    #[test]
    fn effective_lays_settings_over_the_profile() {
        let p = profile();
        let e = effective(&p, &Settings::default());
        assert_eq!(
            (e.project_name.as_str(), e.locales.len(), e.default_locale.as_str()),
            ("Majan", 2, "ar")
        );
        let e = effective(
            &p,
            &with(json!({"project_name": "متجر", "locales": ["ar", "en", "fr"]})),
        );
        assert_eq!(
            (e.project_name.as_str(), e.locales, e.default_locale.as_str()),
            ("متجر", vec!["ar".into(), "en".into(), "fr".into()], "ar")
        );
        // A default that is not listed falls back.
        let e = effective(&p, &with(json!({"locales": ["fr", "en"]})));
        assert_eq!(e.default_locale, "fr");
        let e = effective(&p, &with(json!({"locales": ["fr", "en"], "default_locale": "en"})));
        assert_eq!(e.default_locale, "en");
    }

    #[test]
    fn settings_are_checked() {
        let (p, c) = (profile(), catalog());
        assert!(
            check(
                &p,
                &with(json!({"locales": ["ar", "en", "fr", "ur", "pt-BR", "zh-Hans"]})),
                &c
            )
            .is_ok()
        );
        assert!(check(&p, &with(json!({"locales": []})), &c).is_err());
        assert!(check(&p, &with(json!({"locales": ["ar", "ar"]})), &c).is_err());
        for bad in ["AR", "a", "arabic", "ar_SA", "ar-", "ar-SA-x-y", "../", "ar SA"] {
            assert!(check(&p, &with(json!({"locales": ["ar", bad]})), &c).is_err(), "{bad}");
        }
        assert!(check(&p, &with(json!({"default_locale": "fr"})), &c).is_err());
        assert!(check(&p, &with(json!({"locales": ["ar", "fr"], "default_locale": "fr"})), &c).is_ok());
        // `ar` is required by posts.title.
        let e = check(&p, &with(json!({"locales": ["en"]})), &c)
            .unwrap_err()
            .to_string();
        assert!(e.contains("posts.title"), "{e}");
        assert!(check(&p, &with(json!({"project_name": " "})), &c).is_err());
        assert!(check(&p, &with(json!({"project_name": " x"})), &c).is_err());
        assert!(check(&p, &with(json!({"project_name": "x".repeat(MAX_PROJECT_NAME + 1)})), &c).is_err());
    }

    #[test]
    fn security_settings() {
        let (p, c) = (profile(), catalog());
        let d = Security {
            admin_session_minutes: 120,
            app_session_minutes: 10080,
            otp_signup: true,
            default_country_code: "966".into(),
            admin_password_min: 12,
            app_password_min: 8,
            mcp_oauth: false,
            share_links: false,
            oidc_provider: false,
        };
        assert_eq!(security(&d, &Settings::default()), d);
        let s = with(
            json!({"admin_session_minutes": 30, "otp_signup": false, "default_country_code": "971", "app_password_min": 10, "mcp_oauth": true, "share_links": true}),
        );
        assert!(check(&p, &s, &c).is_ok());
        let e = security(&d, &s);
        assert!(e.mcp_oauth);
        assert!(e.share_links);
        assert_eq!(
            (
                e.admin_session_minutes,
                e.otp_signup,
                e.default_country_code.as_str(),
                e.app_password_min
            ),
            (30, false, "971", 10)
        );
        for bad in [
            json!({"admin_session_minutes": 4}),
            json!({"admin_session_minutes": 30 * 24 * 60 + 1}),
            json!({"app_session_minutes": 0}),
            json!({"default_country_code": "+966"}),
            json!({"default_country_code": "0966"}),
            json!({"default_country_code": "12345"}),
            json!({"admin_password_min": 11}),
            json!({"app_password_min": 7}),
            json!({"app_password_min": 65}),
            json!({"admin_session_minutes": -5}),
        ] {
            let parsed = serde_json::from_value::<Settings>(bad.clone());
            assert!(parsed.map_or(true, |s| check(&p, &s, &c).is_err()), "{bad}");
        }
        // Stored values below the floor are never applied.
        let low = Settings {
            admin_password_min: Some(4),
            ..Default::default()
        };
        assert_eq!(security(&d, &low).admin_password_min, ADMIN_PASSWORD_MIN);
    }

    #[test]
    fn writing_direction() {
        for l in ["ar", "fa", "ur", "he", "ckb", "ar-EG", "ku-Arab", "pa-Arab"] {
            assert!(is_rtl(l), "{l}");
        }
        for l in ["en", "fr", "tr", "zh-Hans", "ku-Latn", "az", "ms"] {
            assert!(!is_rtl(l), "{l}");
        }
    }

    #[test]
    fn app_identity() {
        let (p, c) = (profile(), catalog());
        assert_eq!(
            identity(&Settings::default()),
            Identity {
                email_signup: false,
                signup_role: "customer".into(),
                signup_domains: vec![],
                email_code_login: false,
                redirect_urls: vec![],
            }
        );
        let ok = with(json!({
            "email_signup": true, "email_signup_role": "member", "email_signup_domains": ["example.com", "uni.edu.sa"],
            "email_code_login": true, "auth_redirect_urls": ["https://app.example.com/auth", "myapp://auth"]
        }));
        check(&p, &ok, &c).unwrap();
        assert_eq!(identity(&ok).signup_role, "member");
        for bad in [
            json!({"email_signup_role": "public"}),
            json!({"email_signup_role": "Bad Role"}),
            json!({"email_signup_domains": ["Example.com"]}),
            json!({"email_signup_domains": ["@example.com"]}),
            json!({"email_signup_domains": ["a.com", "a.com"]}),
            json!({"auth_redirect_urls": ["javascript:alert(1)"]}),
            json!({"auth_redirect_urls": ["https://app.example.com/#x"]}),
            json!({"auth_redirect_urls": ["/relative"]}),
            json!({"auth_redirect_urls": ["data:text/html,x"]}),
        ] {
            assert!(check(&p, &with(bad.clone()), &c).is_err(), "{bad}");
        }
    }

    #[test]
    fn files_backups_and_mail() {
        let (p, c) = (profile(), catalog());
        let ok = with(json!({
            "default_disk": "public", "max_upload_bytes": 10485760, "signed_url_seconds": 600,
            "upload_rules": [{"folder": "avatars", "disk": "public", "max_bytes": 2097152, "allowed_types": ["image/*"]}],
            "image_transforms": "presets",
            "image_presets": [{"key": "thumb", "width": 200, "height": 200, "fit": "cover", "format": "webp"}],
            "backup_at": "03:30", "backup_keep": 14,
            "mail_from_address": "no-reply@example.com", "mail_from_name": "متجر"
        }));
        check(&p, &ok, &c).unwrap();
        let st = storage(&p.storage, &ok);
        assert_eq!(
            (
                st.default_disk.as_str(),
                st.max_bytes,
                st.signed_url_ttl_seconds,
                st.rules.len()
            ),
            ("public", 10485760, 600, 1)
        );
        let d = Backups {
            at: Some("02:00".into()),
            keep: 7,
            disk: None,
        };
        assert_eq!(
            backups(&d, &ok),
            Backups {
                at: Some("03:30".into()),
                keep: 14,
                disk: None,
            }
        );
        assert_eq!(backups(&d, &with(json!({"backup_at": "off"}))).at, None);
        assert_eq!(backups(&d, &Settings::default()), d);
        assert_eq!(
            backups(&d, &with(json!({"backup_disk": "local"}))).disk.as_deref(),
            Some("local")
        );
        let env = Backups {
            disk: Some("local".into()),
            ..d.clone()
        };
        assert_eq!(backups(&env, &with(json!({"backup_disk": "off"}))).disk, None);
        check(&p, &with(json!({"backup_disk": "local"})), &c).unwrap();
        check(&p, &with(json!({"backup_disk": "off"})), &c).unwrap();
        check(
            &p,
            &with(json!({"activity_days": 0, "revision_days": 90, "flow_run_days": 3650})),
            &c,
        )
        .unwrap();
        let keep = Retention {
            activity_days: 30,
            ..Retention::default()
        };
        assert_eq!(
            retention(&keep, &with(json!({"revision_days": 90}))),
            Retention {
                activity_days: 30,
                revision_days: 90,
                flow_run_days: 0
            }
        );
        for bad in [
            json!({"default_disk": "nope"}),
            json!({"max_upload_bytes": 10}),
            json!({"signed_url_seconds": 5}),
            json!({"upload_rules": [{"folder": "../etc", "disk": "local"}]}),
            json!({"upload_rules": [{"folder": "/abs", "disk": "local"}]}),
            json!({"upload_rules": [{"folder": "a", "disk": "ghost"}]}),
            json!({"upload_rules": [{"folder": "a", "disk": "local"}, {"folder": "a", "disk": "public"}]}),
            json!({"upload_rules": [{"folder": "a", "disk": "local", "allowed_types": ["image"]}]}),
            json!({"upload_rules": [{"folder": "a", "disk": "public", "visibility": "private"}]}),
            json!({"max_upload_bytes": 2048, "upload_rules": [{"folder": "a", "disk": "public", "max_bytes": 4096}]}),
            json!({"image_presets": [{"key": "Bad Key", "width": 10}]}),
            json!({"image_presets": [{"key": "a", "width": 10}, {"key": "a", "width": 20}]}),
            json!({"image_presets": [{"key": "a"}]}),
            json!({"image_presets": [{"key": "a", "width": 99999}]}),
            json!({"image_presets": [{"key": "a", "width": 10, "fit": "cover"}]}),
            json!({"image_transforms": "some"}),
            json!({"backup_at": "25:00"}),
            json!({"backup_at": "3:00"}),
            json!({"backup_keep": 0}),
            json!({"backup_disk": "public"}),
            json!({"activity_days": 3}),
            json!({"revision_days": 4000}),
            json!({"flow_run_days": 1}),
            json!({"backup_disk": "ghost"}),
            json!({"mail_from_address": "not-an-email"}),
            json!({"mail_from_address": "a@b.com\r\nBcc: x@y.com"}),
            json!({"mail_from_address": "Name <a@b.com>"}),
            json!({"mail_from_name": "x\ny"}),
            json!({"mail_from_name": ""}),
        ] {
            let parsed = serde_json::from_value::<Settings>(bad.clone());
            assert!(parsed.map_or(true, |s| check(&p, &s, &c).is_err()), "{bad}");
        }
    }

    #[test]
    fn transform_policy() {
        let t = |w: Option<u32>, h: Option<u32>, f: Option<Format>| {
            Transform::parse(
                &TransformParams {
                    width: w,
                    height: h,
                    fit: h.map(|_| Fit::Cover),
                    format: f,
                    quality: None,
                },
                "image/png",
            )
            .unwrap()
            .unwrap()
        };
        let any = t(Some(333), None, None);
        assert!(transform_allowed(TransformPolicy::All, &any, Format::Png));
        assert!(!transform_allowed(TransformPolicy::Presets, &any, Format::Png));
        assert!(!transform_allowed(TransformPolicy::None, &any, Format::Png));
        // The panel's thumbnails keep working.
        for p in [TransformPolicy::Presets, TransformPolicy::None] {
            assert!(transform_allowed(p, &t(Some(320), Some(320), None), Format::Png));
            assert!(transform_allowed(p, &t(Some(1200), None, None), Format::Png));
            assert!(!transform_allowed(p, &t(Some(320), Some(100), None), Format::Png));
            assert!(!transform_allowed(
                p,
                &t(Some(320), None, Some(Format::Webp)),
                Format::Png
            ));
        }
    }
}
