use laravel::db::AnyTransaction;

/// Comments on items (`majan_core::collab`). A comment belongs to one item of
/// one collection in one tenant; the author is kept as NULL when the admin is
/// deleted. `mentions` lists the admins that were notified.
pub async fn migrate(tx: &mut AnyTransaction<'_>) -> laravel::Result<()> {
    tx.query(
        "CREATE TABLE majan_comments (
             id BIGSERIAL PRIMARY KEY,
             tenant_id BIGINT NULL REFERENCES majan_tenants (id) ON DELETE CASCADE,
             collection VARCHAR(64) NOT NULL,
             item BIGINT NOT NULL,
             author_id BIGINT NULL REFERENCES majan_admins (id) ON DELETE SET NULL,
             body TEXT NOT NULL,
             mentions BIGINT[] NOT NULL DEFAULT '{}',
             created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
             updated_at TIMESTAMPTZ NOT NULL DEFAULT now(),
             edited_at TIMESTAMPTZ NULL
         );
         CREATE INDEX majan_comments_item ON majan_comments (collection, item, tenant_id);",
    )
    .unprepared()
    .await?;
    Ok(())
}
