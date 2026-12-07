use laravel::db::AnyTransaction;

/// In-panel notifications for admins (flow `notify` steps, approval requests).
pub async fn migrate(tx: &mut AnyTransaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .create("majan_notifications", |t| {
            t.id();
            t.big_integer("admin_id").index();
            // "message" | "approval"
            t.string("kind").default("message");
            t.string("title").nullable();
            t.text("message");
            t.string("link").nullable();
            t.jsonb("data").nullable();
            t.timestamp("read_at").nullable().index();
            t.timestamps();
        })
        .await
}
