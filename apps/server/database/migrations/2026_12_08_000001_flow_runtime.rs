use laravel::db::AnyTransaction;

/// Columns the flow runtime needs to resume runs after a restart.
pub async fn migrate(tx: &mut AnyTransaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .alter("majan_flows", |t| {
            // HMAC secret for webhook triggers.
            t.string("secret").nullable();
        })
        .await?;
    tx.schema()
        .alter("majan_flow_runs", |t| {
            t.string("current_node").nullable();
            t.integer("attempt").default(0);
            // "delay" or "approval" while status = waiting.
            t.string("waiting_for").nullable();
            t.timestamp("resume_at").nullable().index();
            t.jsonb("output").nullable();
            t.text("error").nullable();
            t.integer("depth").default(0);
        })
        .await
}
