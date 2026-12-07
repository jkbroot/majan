use laravel::db::AnyTransaction;

/// The focal point of an image (fractions of width and height) that
/// `fit=cover` keeps in view when it crops.
pub async fn migrate(tx: &mut AnyTransaction<'_>) -> laravel::Result<()> {
    tx.query(
        "ALTER TABLE majan_files
           ADD COLUMN focal_x NUMERIC(4,3) NULL CHECK (focal_x BETWEEN 0 AND 1),
           ADD COLUMN focal_y NUMERIC(4,3) NULL CHECK (focal_y BETWEEN 0 AND 1),
           ADD CONSTRAINT majan_files_focal_pair CHECK ((focal_x IS NULL) = (focal_y IS NULL));",
    )
    .unprepared()
    .await?;
    Ok(())
}
