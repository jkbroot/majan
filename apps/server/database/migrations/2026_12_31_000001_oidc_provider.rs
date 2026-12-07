use laravel::db::AnyTransaction;

/// Majan as an OpenID Connect provider (`services/oidc.rs`).
///
/// - `majan_oidc_clients`: apps that sign people in here. A confidential
///   client keeps only a hash of its secret; in shared tenancy each client
///   belongs to one tenant. `trusted` skips the consent screen.
/// - `majan_oidc_keys`: the ES256 signing key, one row (`slot`), its private
///   part encrypted with `APP_KEY`.
/// - `majan_oidc_tokens`: hashed access tokens, valid only at `userinfo`.
pub async fn migrate(tx: &mut AnyTransaction<'_>) -> laravel::Result<()> {
    tx.query(
        "CREATE TABLE majan_oidc_clients (
             id BIGSERIAL PRIMARY KEY,
             client_id VARCHAR(64) NOT NULL UNIQUE,
             name VARCHAR(100) NOT NULL,
             secret_hash CHAR(64) NULL,
             redirect_uris TEXT[] NOT NULL,
             tenant_id BIGINT NULL REFERENCES majan_tenants (id) ON DELETE CASCADE,
             trusted BOOLEAN NOT NULL DEFAULT false,
             created_by BIGINT NULL REFERENCES majan_admins (id) ON DELETE SET NULL,
             last_used_at TIMESTAMPTZ NULL,
             created_at TIMESTAMPTZ NOT NULL DEFAULT now()
         );
         CREATE TABLE majan_oidc_keys (
             slot SMALLINT PRIMARY KEY DEFAULT 1,
             kid VARCHAR(32) NOT NULL,
             private_key TEXT NOT NULL,
             public_jwk JSONB NOT NULL,
             created_at TIMESTAMPTZ NOT NULL DEFAULT now()
         );
         CREATE TABLE majan_oidc_tokens (
             token_hash CHAR(64) PRIMARY KEY,
             client_id VARCHAR(64) NOT NULL REFERENCES majan_oidc_clients (client_id) ON DELETE CASCADE,
             user_id BIGINT NOT NULL REFERENCES users (id) ON DELETE CASCADE,
             tenant_id BIGINT NULL REFERENCES majan_tenants (id) ON DELETE CASCADE,
             scope TEXT NOT NULL,
             expires_at TIMESTAMPTZ NOT NULL,
             created_at TIMESTAMPTZ NOT NULL DEFAULT now()
         );
         CREATE INDEX majan_oidc_tokens_user ON majan_oidc_tokens (user_id);
         CREATE INDEX majan_oidc_tokens_expires ON majan_oidc_tokens (expires_at);",
    )
    .unprepared()
    .await?;
    Ok(())
}
