use laravel::db::AnyTransaction;

/// Sign-in identities of panel admins (`[[oauth_providers]]` with
/// `panel = true`), keyed by provider and subject, never by email.
pub async fn migrate(tx: &mut AnyTransaction<'_>) -> laravel::Result<()> {
    tx.query(
        "CREATE TABLE majan_admin_identities (
             id BIGSERIAL PRIMARY KEY,
             admin_id BIGINT NOT NULL REFERENCES majan_admins (id) ON DELETE CASCADE,
             provider VARCHAR(64) NOT NULL,
             subject VARCHAR(255) NOT NULL,
             email VARCHAR(255) NULL,
             created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
             last_used_at TIMESTAMPTZ NULL,
             UNIQUE (provider, subject)
         );
         CREATE INDEX majan_admin_identities_admin ON majan_admin_identities (admin_id);",
    )
    .unprepared()
    .await?;
    Ok(())
}
