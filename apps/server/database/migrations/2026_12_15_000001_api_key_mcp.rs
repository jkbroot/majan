use laravel::db::AnyTransaction;

/// API keys reach the MCP server only when this is turned on: a key made for
/// custom endpoints must not gain direct row access by default.
pub async fn migrate(tx: &mut AnyTransaction<'_>) -> laravel::Result<()> {
    tx.query("ALTER TABLE majan_api_keys ADD COLUMN mcp BOOLEAN NOT NULL DEFAULT false")
        .unprepared()
        .await?;
    Ok(())
}
