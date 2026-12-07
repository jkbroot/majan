use laravel::db::AnyTransaction;

/// OAuth 2.1 for the MCP server. Clients come from dynamic registration or
/// from Client ID Metadata Documents (cached here). A grant is one connected
/// app for one admin: hashes of its current access and refresh tokens (the
/// refresh token rotates; the one before is kept to spot reuse), the scope,
/// the tenant and second-factor state of the session that consented.
/// Read-only API keys for MCP get their own flag.
pub async fn migrate(tx: &mut AnyTransaction<'_>) -> laravel::Result<()> {
    tx.query(
        "CREATE TABLE majan_mcp_clients (
             id BIGSERIAL PRIMARY KEY,
             client_id VARCHAR(512) NOT NULL UNIQUE,
             kind VARCHAR(16) NOT NULL,
             name VARCHAR(100) NOT NULL DEFAULT '',
             redirect_uris JSONB NOT NULL,
             fetched_at TIMESTAMPTZ NULL,
             created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
             last_used_at TIMESTAMPTZ NULL
         );
         CREATE TABLE majan_mcp_grants (
             id BIGSERIAL PRIMARY KEY,
             client_id VARCHAR(512) NOT NULL,
             admin_id BIGINT NOT NULL REFERENCES majan_admins (id) ON DELETE CASCADE,
             tenant_id BIGINT NULL REFERENCES majan_tenants (id) ON DELETE CASCADE,
             scope VARCHAR(64) NOT NULL,
             two_factor BOOLEAN NOT NULL DEFAULT false,
             access_hash CHAR(64) NOT NULL UNIQUE,
             access_expires_at TIMESTAMPTZ NOT NULL,
             refresh_hash CHAR(64) NOT NULL UNIQUE,
             previous_refresh_hash CHAR(64) NULL,
             refresh_expires_at TIMESTAMPTZ NOT NULL,
             created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
             last_used_at TIMESTAMPTZ NULL
         );
         CREATE INDEX majan_mcp_grants_admin ON majan_mcp_grants (admin_id);
         CREATE INDEX majan_mcp_grants_previous ON majan_mcp_grants (previous_refresh_hash);
         ALTER TABLE majan_api_keys ADD COLUMN mcp_read_only BOOLEAN NOT NULL DEFAULT false;",
    )
    .unprepared()
    .await?;
    Ok(())
}
