use laravel::console::command;
use laravel::container::Inject;

use crate::services::engine::Engine;
use crate::services::user_data;

/// `majan user:export <id>`: prints everything Majan keeps about an app user
/// as JSON (the right of access). Secrets are never part of it.
#[command("user:export")]
async fn export(
    /// The app user's id.
    id: i64,
    engine: Inject<Engine>,
) -> laravel::Result<()> {
    let Some(data) = user_data::export(&engine, id, None).await? else {
        return Err(laravel::Error::msg(format!("no app user {id}")));
    };
    println!(
        "{}",
        serde_json::to_string_pretty(&data).map_err(|e| laravel::Error::msg(e.to_string()))?
    );
    Ok(())
}

/// `majan user:forget <id> --force`: deletes an app user with what is tied
/// to the account and removes them from the logs (the right to be
/// forgotten). Backups keep the account until they rotate out.
#[command("user:forget")]
async fn forget(
    /// The app user's id.
    id: i64,
    /// Required: this cannot be undone.
    #[arg(long)]
    force: bool,
    engine: Inject<Engine>,
) -> laravel::Result<()> {
    if !force {
        return Err(laravel::Error::msg(
            "this deletes the user for good; run again with --force",
        ));
    }
    if !user_data::forget(&engine, id, None).await? {
        return Err(laravel::Error::msg(format!("no app user {id}")));
    }
    println!("app user {id} forgotten");
    Ok(())
}
