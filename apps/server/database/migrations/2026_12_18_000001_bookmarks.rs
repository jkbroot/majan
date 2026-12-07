use laravel::db::AnyTransaction;

/// Saved views of a collection (`majan_core::bookmark`). A personal view has
/// `admin_id` (and the admin's tenant); a role view has `role`; a view for
/// everyone has neither. `view` holds the filter, sort, search and layout.
pub async fn migrate(tx: &mut AnyTransaction<'_>) -> laravel::Result<()> {
    tx.query(
        "CREATE TABLE majan_bookmarks (
             id BIGSERIAL PRIMARY KEY,
             tenant_id BIGINT NULL,
             collection VARCHAR(64) NOT NULL,
             name VARCHAR(80) NOT NULL,
             scope VARCHAR(16) NOT NULL CHECK (scope IN ('personal', 'role', 'everyone')),
             admin_id BIGINT NULL REFERENCES majan_admins (id) ON DELETE CASCADE,
             role VARCHAR(255) NULL,
             view JSONB NOT NULL,
             created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
             updated_at TIMESTAMPTZ NOT NULL DEFAULT now(),
             CHECK ((scope = 'personal') = (admin_id IS NOT NULL)),
             CHECK ((scope = 'role') = (role IS NOT NULL))
         )",
    )
    .unprepared()
    .await?;
    tx.query("CREATE INDEX majan_bookmarks_collection ON majan_bookmarks (collection)")
        .unprepared()
        .await?;
    tx.query("CREATE INDEX majan_bookmarks_admin ON majan_bookmarks (admin_id)")
        .unprepared()
        .await?;
    Ok(())
}
