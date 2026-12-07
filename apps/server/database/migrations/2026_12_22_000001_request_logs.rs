use laravel::db::AnyTransaction;

/// The request log: one short row per API request (route template, never the
/// raw path or query; no bodies or tokens). Written in batches off the
/// request path and purged after `MAJAN_REQUEST_LOG_DAYS`. Platform super
/// admins read it, so it has no row-level tenant policy; `tenant_id` only
/// records the tenant the request ran in.
pub async fn migrate(tx: &mut AnyTransaction<'_>) -> laravel::Result<()> {
    tx.query(
        "CREATE TABLE majan_request_logs (
             id BIGSERIAL PRIMARY KEY,
             created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
             method VARCHAR(8) NOT NULL,
             route VARCHAR(200) NOT NULL,
             status SMALLINT NOT NULL,
             duration_ms INTEGER NOT NULL,
             actor VARCHAR(40) NOT NULL,
             tenant_id BIGINT NULL,
             ip VARCHAR(45) NOT NULL,
             request_id VARCHAR(64) NULL
         );
         CREATE INDEX majan_request_logs_created ON majan_request_logs (created_at);
         CREATE INDEX majan_request_logs_route ON majan_request_logs (route, created_at);
         CREATE INDEX majan_request_logs_actor ON majan_request_logs (actor, created_at);",
    )
    .unprepared()
    .await?;
    Ok(())
}
