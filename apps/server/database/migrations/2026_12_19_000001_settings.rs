use laravel::db::AnyTransaction;

/// System settings changed from the panel (`majan_core::settings`), laid
/// over `majan.toml`. One row per key; `system` holds the general settings.
pub async fn migrate(tx: &mut AnyTransaction<'_>) -> laravel::Result<()> {
    tx.query(
        "CREATE TABLE majan_settings (
             key VARCHAR(64) PRIMARY KEY,
             value JSONB NOT NULL,
             updated_by BIGINT NULL REFERENCES majan_admins (id) ON DELETE SET NULL,
             updated_at TIMESTAMPTZ NOT NULL DEFAULT now()
         )",
    )
    .unprepared()
    .await?;
    Ok(())
}
