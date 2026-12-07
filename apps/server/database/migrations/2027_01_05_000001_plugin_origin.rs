use laravel::db::AnyTransaction;

/// Where a plugin was installed from: `{index, sha256, version, installed_at}`
/// for a marketplace install, NULL for a manual one (a manual save clears it).
pub async fn migrate(tx: &mut AnyTransaction<'_>) -> laravel::Result<()> {
    tx.query("ALTER TABLE majan_plugins ADD COLUMN origin JSONB NULL")
        .unprepared()
        .await?;
    Ok(())
}
