use laravel::db::AnyTransaction;

/// WebSocket channel grants per policy (`majan_core::channel::ChannelGrant`):
/// `[{pattern, read, publish}]`, none by default.
pub async fn migrate(tx: &mut AnyTransaction<'_>) -> laravel::Result<()> {
    tx.query("ALTER TABLE majan_policies ADD COLUMN channels JSONB NOT NULL DEFAULT '[]'::jsonb")
        .unprepared()
        .await?;
    Ok(())
}
