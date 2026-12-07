use laravel::db::AnyTransaction;

/// Public share links for one item (`services/shares.rs`). Only a hash of the
/// token is kept. A link reads as the admin who made it, limited to
/// `fields` (NULL: every field that admin reads); it ends at `expires_at`,
/// after `max_uses` opens, or when revoked, and goes with its creator.
/// `two_factor` keeps whether the creator had passed 2FA when making it,
/// for policies that require it.
pub async fn migrate(tx: &mut AnyTransaction<'_>) -> laravel::Result<()> {
    tx.query(
        "CREATE TABLE majan_shares (
             id BIGSERIAL PRIMARY KEY,
             tenant_id BIGINT NULL REFERENCES majan_tenants (id) ON DELETE CASCADE,
             collection VARCHAR(64) NOT NULL,
             item BIGINT NOT NULL,
             token_hash CHAR(64) NOT NULL UNIQUE,
             name VARCHAR(120) NOT NULL DEFAULT '',
             fields TEXT[] NULL,
             created_by BIGINT NOT NULL REFERENCES majan_admins (id) ON DELETE CASCADE,
             expires_at TIMESTAMPTZ NULL,
             max_uses INTEGER NULL,
             uses INTEGER NOT NULL DEFAULT 0,
             two_factor BOOLEAN NOT NULL DEFAULT false,
             revoked_at TIMESTAMPTZ NULL,
             last_used_at TIMESTAMPTZ NULL,
             created_at TIMESTAMPTZ NOT NULL DEFAULT now()
         );
         CREATE INDEX majan_shares_item ON majan_shares (collection, item, tenant_id);",
    )
    .unprepared()
    .await?;
    Ok(())
}
