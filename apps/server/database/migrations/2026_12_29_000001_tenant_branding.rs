use laravel::db::AnyTransaction;

/// Branding for each tenant (`services/branding.rs`): a display name, a
/// `#rrggbb` colour and a small raster logo kept in the row (served at
/// `/branding/logo/{logo_key}`, a random key replaced on every upload).
pub async fn migrate(tx: &mut AnyTransaction<'_>) -> laravel::Result<()> {
    tx.query(
        "ALTER TABLE majan_tenants
             ADD COLUMN brand_name VARCHAR(80) NULL,
             ADD COLUMN brand_color VARCHAR(7) NULL,
             ADD COLUMN logo BYTEA NULL,
             ADD COLUMN logo_type VARCHAR(16) NULL,
             ADD COLUMN logo_key CHAR(32) NULL UNIQUE;",
    )
    .unprepared()
    .await?;
    Ok(())
}
