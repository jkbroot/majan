use laravel::console::command;
use laravel::container::Inject;

use crate::services::backup;
use crate::services::engine::Engine;

/// `majan backup`: dumps the database into MAJAN_BACKUP_DIR, copies it to
/// the off-site disk when one is set, and keeps the newest MAJAN_BACKUP_KEEP
/// dumps in each place. Uploads on local disks and APP_KEY are not
/// included: back them up separately.
#[command("backup")]
async fn create() -> laravel::Result<()> {
    let (b, offsite) = backup::create().await?;
    println!("{} ({} bytes)", b.path.display(), b.bytes);
    match offsite {
        backup::Offsite::Off => {}
        backup::Offsite::Stored { disk } => println!("copied to disk `{disk}`"),
        backup::Offsite::Failed { disk, error } => {
            return Err(laravel::Error::msg(format!(
                "the backup is on this machine, but its copy to disk `{disk}` failed: {error}"
            )));
        }
    }
    Ok(())
}

/// `majan backup:list`: the backups here and on the off-site disk, oldest
/// first.
#[command("backup:list")]
async fn list() -> laravel::Result<()> {
    let (all, disk, error) = backup::catalog().await?;
    for b in all {
        let place = match (b.local, b.offsite) {
            (true, true) => "here, off-site",
            (true, false) => "here",
            _ => "off-site",
        };
        println!("{}\t{} bytes\t{place}", b.name, b.bytes);
    }
    if let (Some(d), Some(e)) = (disk, error) {
        eprintln!("disk `{d}` could not be listed: {e}");
    }
    Ok(())
}

/// `majan backup:restore <name|path> --force`: replaces the database objects
/// in the dump with its contents, in one transaction. Stop the server and
/// scheduler first.
#[command("backup:restore")]
async fn restore(
    /// A backup name from `backup:list`, or a path to a dump.
    backup: String,
    /// Fetch the backup from this disk when it is not here (on a new
    /// machine, before the settings are restored).
    #[arg(long)]
    disk: Option<String>,
    /// Required: restoring overwrites the current data.
    #[arg(long)]
    force: bool,
    /// Skip the checksum and APP_KEY tag checks (a dump you made yourself).
    #[arg(long)]
    unchecked: bool,
    engine: Inject<Engine>,
) -> laravel::Result<()> {
    if let Some(name) = crate::services::branches::current() {
        return Err(laravel::Error::msg(format!(
            "this server runs branch `{name}`; restore into the main database instead"
        )));
    }
    if !force {
        return Err(laravel::Error::msg(
            "restoring overwrites the current data; run again with --force",
        ));
    }
    let path = backup::resolve(&backup, disk.as_deref(), unchecked).await?;
    let legacy = backup::restore(&path, engine.pool()).await?;
    println!("restored {}", path.display());
    if legacy {
        println!("this backup predates the rename to Majan: run `majan migrate --force` now");
    }
    Ok(())
}
