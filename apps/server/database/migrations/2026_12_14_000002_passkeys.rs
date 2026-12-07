use laravel::db::AnyTransaction;

/// Passkeys (WebAuthn credentials) of app users. Credential ids are unique;
/// `user_handle` is a random per-user value given to authenticators instead
/// of the user id.
pub async fn migrate(tx: &mut AnyTransaction<'_>) -> laravel::Result<()> {
    tx.query(
        "CREATE TABLE majan_passkeys (
             id BIGSERIAL PRIMARY KEY,
             user_id BIGINT NOT NULL REFERENCES users (id) ON DELETE CASCADE,
             tenant_id BIGINT NULL,
             credential_id BYTEA NOT NULL,
             user_handle BYTEA NOT NULL,
             public_key BYTEA NOT NULL,
             alg INTEGER NOT NULL,
             sign_count BIGINT NOT NULL DEFAULT 0,
             backup_eligible BOOLEAN NOT NULL DEFAULT false,
             backed_up BOOLEAN NOT NULL DEFAULT false,
             name VARCHAR(100) NULL,
             last_used_at TIMESTAMPTZ NULL,
             created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
             updated_at TIMESTAMPTZ NOT NULL DEFAULT now()
         );
         CREATE UNIQUE INDEX majan_passkeys_credential ON majan_passkeys (credential_id);
         CREATE INDEX majan_passkeys_user ON majan_passkeys (user_id);",
    )
    .unprepared()
    .await?;
    Ok(())
}
