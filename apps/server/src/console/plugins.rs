use laravel::console::command;
use laravel::container::Inject;

use crate::services::engine::Engine;
use crate::services::marketplace;

/// `majan plugin:install <id> [--version V]`: installs a plugin from the
/// marketplace index (`MAJAN_MARKETPLACE_INDEX`) through the same checks as the
/// panel: signed index, pinned size and sha256, plugin validation, uses kept,
/// no downgrade; with `--sha256`, only that exact release. Audited as `cli`.
#[command("plugin:install")]
async fn install(
    /// The plugin id in the index.
    id: String,
    /// The version to install (default: the latest in the index).
    #[arg(long)]
    version: Option<String>,
    /// Refuse unless the release in the index has this sha256 (64 lowercase hex).
    #[arg(long)]
    sha256: Option<String>,
    engine: Inject<Engine>,
) -> laravel::Result<()> {
    let done = marketplace::install(&engine, &id, version.as_deref(), sha256.as_deref(), "cli", None)
        .await
        .map_err(|e| laravel::Error::msg(e.to_string()))?;
    println!("installed {} {} (sha256 {})", done.id, done.version, done.sha256);
    Ok(())
}
