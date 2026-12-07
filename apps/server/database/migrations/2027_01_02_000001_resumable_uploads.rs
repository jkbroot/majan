use laravel::db::AnyTransaction;

/// Resumable uploads in progress (tus). The bytes wait in a local scratch
/// file; the row tracks who may continue it and how far it got.
pub async fn migrate(tx: &mut AnyTransaction<'_>) -> laravel::Result<()> {
    tx.query(
        "CREATE TABLE majan_uploads (
            id VARCHAR(64) PRIMARY KEY,
            owner VARCHAR(64) NOT NULL,
            tenant_id BIGINT NULL REFERENCES majan_tenants(id) ON DELETE CASCADE,
            folder VARCHAR(255) NOT NULL DEFAULT '',
            name VARCHAR(255) NOT NULL,
            length BIGINT NOT NULL CHECK (length >= 0),
            received BIGINT NOT NULL DEFAULT 0 CHECK (received >= 0 AND received <= length),
            file_id BIGINT NULL REFERENCES majan_files(id) ON DELETE SET NULL,
            created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
            expires_at TIMESTAMPTZ NOT NULL
        );
        CREATE INDEX majan_uploads_owner ON majan_uploads (owner) WHERE file_id IS NULL;
        CREATE INDEX majan_uploads_expires ON majan_uploads (expires_at);",
    )
    .unprepared()
    .await?;
    Ok(())
}
