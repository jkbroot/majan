use laravel::db::AnyTransaction;

/// Database branches (`majan_core::branch`): one row per branch database
/// made from this one. The branch database itself holds a `majan_branch`
/// marker row, written when it is made, not by a migration.
pub async fn migrate(tx: &mut AnyTransaction<'_>) -> laravel::Result<()> {
    tx.query(
        "CREATE TABLE majan_branches (
             id BIGSERIAL PRIMARY KEY,
             name VARCHAR(30) NOT NULL UNIQUE,
             database VARCHAR(63) NOT NULL UNIQUE,
             data VARCHAR(8) NOT NULL CHECK (data IN ('model', 'copy')),
             created_by BIGINT NULL,
             created_at TIMESTAMPTZ NOT NULL DEFAULT now()
         )",
    )
    .unprepared()
    .await?;
    Ok(())
}
