use laravel::db::AnyTransaction;

/// Links app users to an external identity (JWT `sub` from another system).
pub async fn migrate(tx: &mut AnyTransaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .alter("users", |t| {
            t.string("external_id").nullable().unique();
        })
        .await
}
