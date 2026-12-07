//! Deletes logs past the retention set in the panel or the environment:
//! the activity log, item revisions and finished flow runs. Nothing is
//! deleted while a retention is 0 (the default).
//!
//! Rows go in batches, so a first run on a large log does not hold one long
//! lock. A revert that names a purged revision finds nothing (404).

use super::engine::Engine;

/// Rows deleted per statement.
const BATCH: i64 = 5_000;

/// What one purge removed.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, serde::Serialize)]
pub struct Purged {
    pub activity: u64,
    pub revisions: u64,
    pub flow_runs: u64,
}

/// Deletes, batch by batch, the rows of a fixed statement (`$1` days, `$2` batch).
async fn purge_table(engine: &Engine, sql: &'static str, days: u32) -> laravel::Result<u64> {
    if days == 0 {
        return Ok(0);
    }
    let mut total = 0;
    loop {
        let n = sqlx::query(sqlx::AssertSqlSafe(sql))
            .bind(days as i32)
            .bind(BATCH)
            .execute(engine.pool())
            .await
            .map_err(|e| laravel::Error::msg(e.to_string()))?
            .rows_affected();
        total += n;
        if n < BATCH as u64 {
            return Ok(total);
        }
    }
}

pub async fn purge(engine: &Engine) -> laravel::Result<Purged> {
    let r = super::settings::retention(engine).await?;
    let out = Purged {
        activity: purge_table(
            engine,
            "DELETE FROM majan_activity WHERE id IN (SELECT id FROM majan_activity
             WHERE created_at < now() - make_interval(days => $1) ORDER BY id LIMIT $2)",
            r.activity_days,
        )
        .await?,
        revisions: purge_table(
            engine,
            "DELETE FROM majan_revisions WHERE id IN (SELECT id FROM majan_revisions
             WHERE created_at < now() - make_interval(days => $1) ORDER BY id LIMIT $2)",
            r.revision_days,
        )
        .await?,
        // Running and waiting runs are kept: a delayed or approval step resumes them.
        flow_runs: purge_table(
            engine,
            "DELETE FROM majan_flow_runs WHERE id IN (SELECT id FROM majan_flow_runs
             WHERE status IN ('done', 'failed') AND updated_at < now() - make_interval(days => $1)
             ORDER BY id LIMIT $2)",
            r.flow_run_days,
        )
        .await?,
    };
    if out != Purged::default() {
        tracing::info!(
            activity = out.activity,
            revisions = out.revisions,
            flow_runs = out.flow_runs,
            "old logs deleted"
        );
    }
    Ok(out)
}
