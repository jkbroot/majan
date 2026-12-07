use laravel::db::AnyTransaction;

/// A custom domain per tenant (`portal.acme.com`), resolved like a subdomain
/// when `tenant_resolution = "subdomain"`. Stored lowercase; one tenant each.
pub async fn migrate(tx: &mut AnyTransaction<'_>) -> laravel::Result<()> {
    tx.query("ALTER TABLE majan_tenants ADD COLUMN domain VARCHAR(253) NULL UNIQUE;")
        .unprepared()
        .await?;
    Ok(())
}
