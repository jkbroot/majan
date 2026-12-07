//! Loads and validates the install profile (`majan.toml`).
use std::sync::OnceLock;

use majan_core::install::InstallProfile;

static PROFILE: OnceLock<InstallProfile> = OnceLock::new();

pub fn load() -> laravel::Result<&'static InstallProfile> {
    if let Some(p) = PROFILE.get() {
        return Ok(p);
    }
    // Installs from before the rename keep their `asas.toml`.
    let path = std::env::var("MAJAN_PROFILE").unwrap_or_else(|_| {
        let legacy = std::path::Path::new("asas.toml");
        if !std::path::Path::new("majan.toml").exists() && legacy.exists() { "asas.toml" } else { "majan.toml" }.into()
    });
    let text = std::fs::read_to_string(&path)
        .map_err(|e| laravel::Error::msg(format!("cannot read install profile {path}: {e}")))?;
    let profile: InstallProfile =
        toml::from_str(&text).map_err(|e| laravel::Error::msg(format!("invalid {path}: {e}")))?;
    profile.validate().map_err(|e| laravel::Error::msg(e.to_string()))?;
    Ok(PROFILE.get_or_init(|| profile))
}
