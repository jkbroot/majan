use laravel::db::AnyTransaction;

/// Encrypted TOTP secrets are longer than 255 characters.
pub async fn migrate(tx: &mut AnyTransaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .alter("majan_admins", |t| {
            t.text("totp_secret").nullable().change();
        })
        .await
}
