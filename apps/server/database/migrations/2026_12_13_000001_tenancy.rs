use laravel::db::AnyTransaction;

/// Tenants for `shared_database` installs, and the database role used for
/// Row-Level Security. Harmless in single-tenant installs.
pub async fn migrate(tx: &mut AnyTransaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .create("majan_tenants", |t| {
            t.id();
            t.string("slug").unique();
            t.string("name");
            t.boolean("active").default(true);
            t.timestamps();
        })
        .await?;
    // NULL = platform admin (every tenant); otherwise the admin's own tenant.
    tx.schema()
        .alter("majan_admins", |t| {
            t.big_integer("tenant_id").nullable().index();
        })
        .await?;
    tx.schema()
        .alter("majan_files", |t| {
            t.big_integer("tenant_id").nullable().index();
        })
        .await?;
    tx.schema()
        .alter("majan_api_keys", |t| {
            t.big_integer("tenant_id").nullable().index();
        })
        .await?;

    // The same person may use several tenants: identities are unique per
    // tenant (tenant 0 = single install), and only when present, so many
    // phone-only users may have no email.
    tx.query(
        "ALTER TABLE users DROP CONSTRAINT IF EXISTS users_email_unique;
         ALTER TABLE users DROP CONSTRAINT IF EXISTS users_phone_unique;
         ALTER TABLE users DROP CONSTRAINT IF EXISTS users_external_id_unique;
         CREATE UNIQUE INDEX users_tenant_email_unique ON users ((coalesce(tenant_id, 0)), email) WHERE email IS NOT NULL;
         CREATE UNIQUE INDEX users_tenant_phone_unique ON users ((coalesce(tenant_id, 0)), phone) WHERE phone IS NOT NULL;
         CREATE UNIQUE INDEX users_tenant_external_id_unique ON users ((coalesce(tenant_id, 0)), external_id) WHERE external_id IS NOT NULL;",
    )
    .unprepared()
    .await?;

    // Superusers bypass RLS even with FORCE, so data queries switch to this
    // role inside their transaction. Creating it needs CREATEROLE; where that
    // is missing (managed databases), connect as a non-superuser instead and
    // set MAJAN_RLS_ROLE= (empty) so FORCE ROW LEVEL SECURITY applies directly.
    tx.query(
        "DO $$
        BEGIN
            IF NOT EXISTS (SELECT 1 FROM pg_roles WHERE rolname = 'majan_app') THEN
                CREATE ROLE majan_app NOLOGIN NOSUPERUSER NOBYPASSRLS;
            END IF;
            EXECUTE format('GRANT majan_app TO %I', current_user);
            GRANT USAGE ON SCHEMA public TO majan_app;
            GRANT SELECT, INSERT, UPDATE, DELETE ON ALL TABLES IN SCHEMA public TO majan_app;
            GRANT USAGE, SELECT ON ALL SEQUENCES IN SCHEMA public TO majan_app;
            ALTER DEFAULT PRIVILEGES IN SCHEMA public GRANT SELECT, INSERT, UPDATE, DELETE ON TABLES TO majan_app;
            ALTER DEFAULT PRIVILEGES IN SCHEMA public GRANT USAGE, SELECT ON SEQUENCES TO majan_app;
        EXCEPTION WHEN insufficient_privilege THEN
            RAISE NOTICE 'majan_app role not created: %', SQLERRM;
        END
        $$",
    )
    .unprepared()
    .await?;
    Ok(())
}
