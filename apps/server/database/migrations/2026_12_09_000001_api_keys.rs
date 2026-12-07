use laravel::db::AnyTransaction;

/// Server-to-server API keys. Only a SHA-256 hash of the key is stored; each
/// key acts with exactly one access policy.
pub async fn migrate(tx: &mut AnyTransaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .create("majan_api_keys", |t| {
            t.id();
            t.string("name");
            // First characters of the key, shown in the panel to recognise it.
            t.string("prefix");
            t.string("key_hash").unique();
            t.string("policy_key");
            t.boolean("active").default(true);
            t.timestamp("expires_at").nullable();
            t.timestamp("last_used_at").nullable();
            t.timestamps();
        })
        .await
}
