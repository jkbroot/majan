use laravel::db::AnyTransaction;

/// Item revisions: one row per create, update, delete or revert of a user
/// collection item. `data` is the item's column values after the write
/// (before it for a delete); `delta` holds the changed fields with their old
/// and new values. Tenant isolation is an explicit `tenant_id` filter, as for
/// `majan_files`.
pub async fn migrate(tx: &mut AnyTransaction<'_>) -> laravel::Result<()> {
    tx.query(
        "CREATE TABLE majan_revisions (
             id BIGSERIAL PRIMARY KEY,
             tenant_id BIGINT NULL,
             collection VARCHAR(64) NOT NULL,
             item BIGINT NOT NULL,
             action VARCHAR(16) NOT NULL,
             actor VARCHAR(128) NULL,
             reverted_from BIGINT NULL,
             data JSONB NOT NULL,
             delta JSONB NOT NULL,
             created_at TIMESTAMPTZ NOT NULL DEFAULT now()
         )",
    )
    .unprepared()
    .await?;
    tx.query("CREATE INDEX majan_revisions_item ON majan_revisions (collection, item, id)")
        .unprepared()
        .await?;
    Ok(())
}
