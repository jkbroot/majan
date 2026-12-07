use laravel::db::AnyTransaction;

/// Activity rows were written without timestamps, so they could not age out
/// of a retention. New rows get the time of their insert; existing ones get
/// the time of this migration (their order is still their id), so a
/// retention removes them that many days from now.
pub async fn migrate(tx: &mut AnyTransaction<'_>) -> laravel::Result<()> {
    tx.query(
        "ALTER TABLE majan_activity
           ALTER COLUMN created_at SET DEFAULT now(),
           ALTER COLUMN updated_at SET DEFAULT now();
         UPDATE majan_activity SET created_at = now() WHERE created_at IS NULL;
         UPDATE majan_activity SET updated_at = created_at WHERE updated_at IS NULL;",
    )
    .unprepared()
    .await?;
    Ok(())
}
