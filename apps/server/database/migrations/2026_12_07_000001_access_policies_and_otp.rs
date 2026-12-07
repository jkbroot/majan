use laravel::db::{self, AnyTransaction};

/// Access policies seed data, phone-only app users and OTP challenges.
pub async fn migrate(tx: &mut AnyTransaction<'_>) -> laravel::Result<()> {
    // Phone-only accounts have no email.
    tx.schema()
        .alter("users", |t| {
            t.string("email").nullable().change();
        })
        .await?;

    tx.schema()
        .create("majan_otp_challenges", |t| {
            t.id();
            t.string("phone").index();
            t.string("code_hash");
            t.integer("attempts").default(0);
            t.string("ip").nullable();
            t.timestamp("consumed_at").nullable();
            t.timestamps();
        })
        .await?;

    tx.schema()
        .alter("majan_roles", |t| {
            t.unique(["scope", "name"]);
        })
        .await?;

    // Default roles: panel "admin"; app "customer" (signed in) and "public" (anonymous).
    db::query!(
        "INSERT INTO majan_roles (scope, name, created_at, updated_at) VALUES
           ('panel', 'admin', now(), now()), ('app', 'customer', now(), now()), ('app', 'public', now(), now())"
    )
    .insert()
    .await?;

    // Full access for the panel "admin" role.
    db::query!(
        "INSERT INTO majan_policies (key, name, admin_access, panel_access, created_at, updated_at)
         VALUES ('administrator', 'Administrator', true, true, now(), now())"
    )
    .insert()
    .await?;
    db::query!(
        "INSERT INTO majan_policy_attachments (policy_key, role, principal_kind, created_at, updated_at)
         VALUES ('administrator', 'admin', 'admin', now(), now())"
    )
    .insert()
    .await?;
    Ok(())
}
