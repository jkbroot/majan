use laravel::db::AnyTransaction;

/// Plugins installed at run time: JSON manifests of sandboxed JavaScript
/// operations. Platform-wide (not per tenant), like flows and endpoints.
pub async fn migrate(tx: &mut AnyTransaction<'_>) -> laravel::Result<()> {
    tx.query(
        "CREATE TABLE majan_plugins (
             id VARCHAR(64) PRIMARY KEY,
             version VARCHAR(32) NOT NULL,
             definition JSONB NOT NULL,
             enabled BOOLEAN NOT NULL DEFAULT true,
             created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
             updated_at TIMESTAMPTZ NOT NULL DEFAULT now()
         )",
    )
    .unprepared()
    .await?;
    Ok(())
}
