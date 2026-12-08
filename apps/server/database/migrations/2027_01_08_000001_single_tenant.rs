use laravel::db::AnyTransaction;

/// Majan is single-tenant. This removes what earlier multi-tenant versions
/// left in the database: the `majan_tenants` table, every `tenant_id` column
/// of the install's schema, and the Row-Level Security policies on collection
/// tables. Unique indexes that included `tenant_id` (dropped with the column)
/// are recreated on their remaining columns.
///
/// An install that still holds tenant data is refused with no change: it
/// belongs on the multi-tenant branch.
pub async fn migrate(tx: &mut AnyTransaction<'_>) -> laravel::Result<()> {
    tx.query(
        r#"DO $$
DECLARE
    r record;
    found boolean;
    cols text;
    pending text[] := '{}';
    stmt text;
BEGIN
    -- Refuse an install with tenant data before changing anything.
    IF to_regclass('majan_tenants') IS NOT NULL THEN
        EXECUTE 'SELECT EXISTS (SELECT 1 FROM majan_tenants)' INTO found;
        IF found THEN
            RAISE EXCEPTION 'this database has tenants; multi-tenancy was removed from this version, use the multi-tenant branch';
        END IF;
    END IF;
    IF EXISTS (SELECT 1 FROM pg_namespace WHERE nspname LIKE 'majan\_tenant\_%') THEN
        RAISE EXCEPTION 'this database has tenant schemas (majan_tenant_*); multi-tenancy was removed from this version, use the multi-tenant branch';
    END IF;
    FOR r IN
        SELECT c.relname
        FROM pg_class c JOIN pg_attribute a ON a.attrelid = c.oid
        WHERE c.relnamespace = current_schema()::regnamespace AND c.relkind IN ('r', 'p')
          AND a.attname = 'tenant_id' AND a.attnum > 0 AND NOT a.attisdropped
    LOOP
        EXECUTE format('SELECT EXISTS (SELECT 1 FROM %I WHERE tenant_id IS NOT NULL)', r.relname) INTO found;
        IF found THEN
            RAISE EXCEPTION 'table % has rows of a tenant; multi-tenancy was removed from this version, use the multi-tenant branch', r.relname;
        END IF;
    END LOOP;

    -- Row-Level Security of collection tables.
    FOR r IN
        SELECT tablename FROM pg_policies
        WHERE schemaname = current_schema() AND policyname = 'majan_tenant_isolation'
    LOOP
        EXECUTE format('DROP POLICY majan_tenant_isolation ON %I', r.tablename);
        EXECUTE format('ALTER TABLE %I NO FORCE ROW LEVEL SECURITY', r.tablename);
        EXECUTE format('ALTER TABLE %I DISABLE ROW LEVEL SECURITY', r.tablename);
    END LOOP;

    -- Unique indexes on plain columns that include tenant_id (collection
    -- fields marked unique, single-item collections): rebuilt on the other
    -- columns under the same name once the column is gone.
    FOR r IN
        SELECT t.relname AS tbl, ix.relname AS idx, con.conname,
               pg_get_expr(i.indpred, i.indrelid) AS pred, i.indexrelid
        FROM pg_index i
        JOIN pg_class t ON t.oid = i.indrelid
        JOIN pg_class ix ON ix.oid = i.indexrelid
        JOIN pg_attribute a ON a.attrelid = t.oid AND a.attname = 'tenant_id'
        LEFT JOIN pg_constraint con ON con.conindid = i.indexrelid AND con.contype = 'u'
        WHERE t.relnamespace = current_schema()::regnamespace
          AND i.indisunique AND NOT i.indisprimary AND i.indexprs IS NULL
          AND a.attnum = ANY (i.indkey::int2[])
    LOOP
        SELECT string_agg(quote_ident(a2.attname), ', ' ORDER BY k.ord) INTO cols
        FROM pg_index i2,
             unnest(i2.indkey::int2[]) WITH ORDINALITY AS k(attnum, ord)
             JOIN pg_attribute a2 ON a2.attnum = k.attnum
        WHERE i2.indexrelid = r.indexrelid AND a2.attrelid = i2.indrelid AND a2.attname <> 'tenant_id';
        IF cols IS NULL THEN
            IF r.idx LIKE 'majan\_single\_%' THEN
                stmt := format('CREATE UNIQUE INDEX %I ON %I ((%I IS NOT NULL))', r.idx, r.tbl, 'id');
            ELSE
                CONTINUE;
            END IF;
        ELSIF r.conname IS NOT NULL THEN
            stmt := format('ALTER TABLE %I ADD CONSTRAINT %I UNIQUE (%s)', r.tbl, r.conname, cols);
        ELSE
            stmt := format('CREATE UNIQUE INDEX %I ON %I (%s)', r.idx, r.tbl, cols);
        END IF;
        IF r.pred IS NOT NULL AND r.conname IS NULL THEN
            stmt := stmt || ' WHERE ' || r.pred;
        END IF;
        pending := pending || stmt;
    END LOOP;

    -- Every tenant_id column of the install's schema.
    FOR r IN
        SELECT c.relname
        FROM pg_class c JOIN pg_attribute a ON a.attrelid = c.oid
        WHERE c.relnamespace = current_schema()::regnamespace AND c.relkind IN ('r', 'p')
          AND a.attname = 'tenant_id' AND a.attnum > 0 AND NOT a.attisdropped
    LOOP
        EXECUTE format('ALTER TABLE %I DROP COLUMN tenant_id', r.relname);
    END LOOP;

    FOREACH stmt IN ARRAY pending LOOP
        EXECUTE stmt;
    END LOOP;

    DROP TABLE IF EXISTS majan_tenants;

    -- System tables whose unique indexes used coalesce(tenant_id, 0).
    IF NOT EXISTS (SELECT 1 FROM pg_constraint WHERE conrelid = 'users'::regclass AND conname = 'users_email_unique') THEN
        ALTER TABLE users ADD CONSTRAINT users_email_unique UNIQUE (email);
    END IF;
    IF NOT EXISTS (SELECT 1 FROM pg_constraint WHERE conrelid = 'users'::regclass AND conname = 'users_phone_unique') THEN
        ALTER TABLE users ADD CONSTRAINT users_phone_unique UNIQUE (phone);
    END IF;
    IF NOT EXISTS (SELECT 1 FROM pg_constraint WHERE conrelid = 'users'::regclass AND conname = 'users_external_id_unique') THEN
        ALTER TABLE users ADD CONSTRAINT users_external_id_unique UNIQUE (external_id);
    END IF;
    IF NOT EXISTS (SELECT 1 FROM pg_constraint WHERE conrelid = 'majan_flows'::regclass AND contype = 'u') THEN
        ALTER TABLE majan_flows ADD CONSTRAINT majan_flows_key_unique UNIQUE (key);
    END IF;
END
$$;
CREATE UNIQUE INDEX IF NOT EXISTS majan_user_identities_unique ON majan_user_identities (provider, subject);
CREATE UNIQUE INDEX IF NOT EXISTS majan_versions_key ON majan_versions (collection, item, key);
CREATE INDEX IF NOT EXISTS majan_email_challenges_address ON majan_email_challenges (email, created_at);
CREATE INDEX IF NOT EXISTS majan_comments_item ON majan_comments (collection, item);
CREATE INDEX IF NOT EXISTS majan_shares_item ON majan_shares (collection, item);
CREATE INDEX IF NOT EXISTS majan_flow_runs_key_idx ON majan_flow_runs (flow_key, id DESC);"#,
    )
    .unprepared()
    .await?;

    // The `majan_app` role only served Row-Level Security. It is cluster-wide
    // (other databases may use it), so it stays; its grants in this schema go,
    // so new backups no longer refer to it.
    tx.query(
        "DO $$
        BEGIN
            IF EXISTS (SELECT 1 FROM pg_roles WHERE rolname = 'majan_app') THEN
                EXECUTE format('REVOKE ALL ON ALL TABLES IN SCHEMA %I FROM majan_app', current_schema());
                EXECUTE format('REVOKE ALL ON ALL SEQUENCES IN SCHEMA %I FROM majan_app', current_schema());
                EXECUTE format('REVOKE ALL ON SCHEMA %I FROM majan_app', current_schema());
                EXECUTE format('ALTER DEFAULT PRIVILEGES IN SCHEMA %I REVOKE ALL ON TABLES FROM majan_app', current_schema());
                EXECUTE format('ALTER DEFAULT PRIVILEGES IN SCHEMA %I REVOKE ALL ON SEQUENCES FROM majan_app', current_schema());
            END IF;
        EXCEPTION WHEN insufficient_privilege THEN
            RAISE NOTICE 'majan_app grants not revoked: %', SQLERRM;
        END
        $$",
    )
    .unprepared()
    .await?;
    Ok(())
}
