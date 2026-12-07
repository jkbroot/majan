use laravel::db::AnyTransaction;

/// Two-factor sign-in for panel users.
pub async fn migrate(tx: &mut AnyTransaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .alter("majan_admins", |t| {
            t.boolean("totp_enabled").default(false);
            // Last accepted TOTP time step: a code is never accepted twice.
            t.big_integer("totp_last_step").nullable();
            // SHA-256 hashes of unused recovery codes.
            t.jsonb("recovery_codes").nullable();
        })
        .await?;
    tx.schema()
        .alter("majan_admin_tokens", |t| {
            // Session passed a second factor.
            t.boolean("two_factor").default(false);
            // Password accepted, code still required: grants no access.
            t.boolean("pending").default(false);
            t.integer("attempts").default(0);
        })
        .await
}
