use laravel::db::AnyTransaction;

/// The tenant an activity row happened in (NULL: platform or single install),
/// so a tenant admin can read their own tenant's activity. Older rows stay
/// NULL and are seen by platform admins only.
pub async fn migrate(tx: &mut AnyTransaction<'_>) -> laravel::Result<()> {
    tx.query(
        "ALTER TABLE majan_activity ADD COLUMN tenant_id BIGINT NULL;
         CREATE INDEX majan_activity_tenant_idx ON majan_activity (tenant_id, id DESC) WHERE tenant_id IS NOT NULL;",
    )
    .unprepared()
    .await?;
    Ok(())
}
