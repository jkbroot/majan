use laravel::db::AnyTransaction;

/// Named draft versions of items (`majan_core::version`). `delta` holds the
/// fields the version changes; `publish_at` schedules its promotion, run by
/// the scheduler as the version's author. Tenant isolation is an explicit
/// `tenant_id`, as for revisions.
pub async fn migrate(tx: &mut AnyTransaction<'_>) -> laravel::Result<()> {
    tx.query(
        "CREATE TABLE majan_versions (
             id BIGSERIAL PRIMARY KEY,
             tenant_id BIGINT NULL,
             collection VARCHAR(64) NOT NULL,
             item BIGINT NOT NULL,
             key VARCHAR(64) NOT NULL,
             name VARCHAR(255) NOT NULL,
             delta JSONB NOT NULL DEFAULT '{}'::jsonb,
             author VARCHAR(64) NOT NULL,
             publish_at TIMESTAMPTZ NULL,
             publish_error TEXT NULL,
             created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
             updated_at TIMESTAMPTZ NOT NULL DEFAULT now()
         );
         CREATE UNIQUE INDEX majan_versions_key ON majan_versions ((coalesce(tenant_id, 0)), collection, item, key);
         CREATE INDEX majan_versions_due ON majan_versions (publish_at) WHERE publish_at IS NOT NULL;",
    )
    .unprepared()
    .await?;
    Ok(())
}
