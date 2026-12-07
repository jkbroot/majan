use laravel::console::command;
use laravel::container::Inject;

use crate::services::engine::Engine;

/// `majan logs:prune`: deletes the activity log, item revisions and
/// finished flow runs past their retention now (the scheduler does it
/// hourly). Nothing is deleted while a retention is 0.
#[command("logs:prune")]
async fn prune(engine: Inject<Engine>) -> laravel::Result<()> {
    let p = crate::services::retention::purge(&engine).await?;
    println!(
        "activity: {}, revisions: {}, flow runs: {}",
        p.activity, p.revisions, p.flow_runs
    );
    Ok(())
}
