use laravel::db::AnyTransaction;

/// Sign-in identities from OIDC / social providers, and short-lived
/// single-use challenges (sign-in state, one-time login codes, passkey
/// challenges). Challenges are taken with `DELETE … RETURNING`, so a value
/// can be used once even under concurrent requests.
pub async fn migrate(tx: &mut AnyTransaction<'_>) -> laravel::Result<()> {
    tx.query(
        "CREATE TABLE majan_user_identities (
             id BIGSERIAL PRIMARY KEY,
             user_id BIGINT NOT NULL REFERENCES users (id) ON DELETE CASCADE,
             tenant_id BIGINT NULL,
             provider VARCHAR(63) NOT NULL,
             subject VARCHAR(255) NOT NULL,
             email VARCHAR(255) NULL,
             last_used_at TIMESTAMPTZ NULL,
             created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
             updated_at TIMESTAMPTZ NOT NULL DEFAULT now()
         );
         CREATE UNIQUE INDEX majan_user_identities_unique ON majan_user_identities ((coalesce(tenant_id, 0)), provider, subject);
         CREATE INDEX majan_user_identities_user ON majan_user_identities (user_id);
         CREATE TABLE majan_auth_challenges (
             id BIGSERIAL PRIMARY KEY,
             kind VARCHAR(32) NOT NULL,
             key_hash CHAR(64) NOT NULL,
             payload JSONB NOT NULL,
             expires_at TIMESTAMPTZ NOT NULL,
             created_at TIMESTAMPTZ NOT NULL DEFAULT now()
         );
         CREATE UNIQUE INDEX majan_auth_challenges_key ON majan_auth_challenges (kind, key_hash);
         CREATE INDEX majan_auth_challenges_expiry ON majan_auth_challenges (expires_at);",
    )
    .unprepared()
    .await?;
    Ok(())
}
