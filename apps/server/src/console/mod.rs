//! Console commands (`majan <command>`) and the schedule (`majan schedule:work`).
mod backup;
mod branches;
mod install;
mod plugins;
mod retention;
mod schema;
mod templates;
mod types;
mod users;

use laravel::container::Inject;
use laravel::schedule::{self, Schedule};

use crate::services::engine::Engine;

#[schedule::tasks]
fn schedule(schedule: &mut Schedule) {
    // Starts scheduled flows, resumes delayed runs and recovers interrupted ones.
    schedule.call(flows_tick).every_minute();
    // The daily database backup, at the time set in the panel or MAJAN_BACKUP_AT (UTC).
    schedule.call(backup_tick).every_minute();
    // Publishes content versions at their scheduled time.
    schedule.call(versions_tick).every_minute();
    // Deletes request logs older than MAJAN_REQUEST_LOG_DAYS.
    schedule.call(request_logs_tick).hourly();
    // Deletes activity, revisions and finished flow runs past their retention (off by default).
    schedule.call(retention_tick).hourly();
}

async fn retention_tick(engine: Inject<Engine>) -> laravel::Result<()> {
    crate::services::retention::purge(&engine).await.map(|_| ())
}

async fn request_logs_tick(engine: Inject<Engine>) -> laravel::Result<()> {
    crate::services::observability::purge(&engine).await.map(|_| ())
}

async fn versions_tick(engine: Inject<Engine>) -> laravel::Result<()> {
    crate::services::versions::publish_due(&engine).await
}

async fn backup_tick(engine: Inject<Engine>) -> laravel::Result<()> {
    // A branch shares nothing with backups: its parent is the one to back up.
    if crate::services::branches::current().is_some() {
        return Ok(());
    }
    let Some(at) = crate::services::settings::backups(&engine).await?.at else {
        return Ok(());
    };
    let now = sqlx::types::chrono::Utc::now().format("%H:%M").to_string();
    if now != at {
        return Ok(());
    }
    crate::services::backup::create().await.map(|_| ())
}

async fn flows_tick(engine: Inject<Engine>) -> laravel::Result<()> {
    crate::services::flows::tick(&engine).await
}
