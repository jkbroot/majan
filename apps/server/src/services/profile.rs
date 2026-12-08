//! Loads and validates the install profile (`majan.toml`).
use std::sync::OnceLock;

use majan_core::install::InstallProfile;

static PROFILE: OnceLock<InstallProfile> = OnceLock::new();

fn path() -> String {
    // Installs from before the rename keep their `asas.toml`.
    std::env::var("MAJAN_PROFILE").unwrap_or_else(|_| {
        let legacy = std::path::Path::new("asas.toml");
        if !std::path::Path::new("majan.toml").exists() && legacy.exists() { "asas.toml" } else { "majan.toml" }.into()
    })
}

/// Refuses to start (server and every command) on a profile that asks for
/// tenants. A missing or unreadable profile is left to [`load`].
pub fn check_tenancy() -> laravel::Result<()> {
    let Ok(text) = std::fs::read_to_string(path()) else {
        return Ok(());
    };
    let Ok(value) = toml::from_str::<toml::Table>(&text) else {
        return Ok(());
    };
    let tenancy = value.get("tenancy").map(|v| v.as_str().unwrap_or("?"));
    majan_core::install::check_tenancy(tenancy).map_err(|e| laravel::Error::msg(e.to_string()))
}

pub fn load() -> laravel::Result<&'static InstallProfile> {
    if let Some(p) = PROFILE.get() {
        return Ok(p);
    }
    let path = path();
    let text = std::fs::read_to_string(&path)
        .map_err(|e| laravel::Error::msg(format!("cannot read install profile {path}: {e}")))?;
    let profile: InstallProfile =
        toml::from_str(&text).map_err(|e| laravel::Error::msg(format!("invalid {path}: {e}")))?;
    profile.validate().map_err(|e| laravel::Error::msg(e.to_string()))?;
    Ok(PROFILE.get_or_init(|| profile))
}
