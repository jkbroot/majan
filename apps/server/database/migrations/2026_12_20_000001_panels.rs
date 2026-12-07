use laravel::db::AnyTransaction;

/// App panels (`majan_core::panel`): navigation, resources and dashboards for
/// app users, keyed by a short identifier. Panels are platform-wide (no
/// tenant): in multi-tenant installs every tenant gets the same panels and
/// its own data.
pub async fn migrate(tx: &mut AnyTransaction<'_>) -> laravel::Result<()> {
    tx.query(
        "CREATE TABLE majan_panels (
             key VARCHAR(40) PRIMARY KEY,
             definition JSONB NOT NULL,
             version BIGINT NOT NULL DEFAULT 1,
             updated_by BIGINT NULL REFERENCES majan_admins (id) ON DELETE SET NULL,
             created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
             updated_at TIMESTAMPTZ NOT NULL DEFAULT now()
         )",
    )
    .unprepared()
    .await?;
    Ok(())
}
