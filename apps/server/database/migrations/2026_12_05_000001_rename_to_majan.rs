use laravel::db::AnyTransaction;

/// The project was called Asas before it became Majan. Databases created
/// before the rename hold `asas_*` names; this renames them in place. Data,
/// grants and foreign keys follow (PostgreSQL tracks them by object id).
/// Every step checks before it acts, so a fresh database (already `majan_*`)
/// passes through unchanged. The migration file names keep their old words:
/// they are the identity of already applied migrations.
///
/// The file is dated before every system migration, so on an install that
/// is behind it runs before pending migrations that already use the new
/// names; on a fresh database it finds nothing to rename.
///
/// Renamed:
/// - system tables, sequences, indexes and constraints in `public` and in
///   tenant schemas (`asas_*` to `majan_*`), including generated index and
///   constraint names on collection tables;
/// - tenant schemas (`asas_tenant_<id>` to `majan_tenant_<id>`);
/// - the RLS policy on tenant tables, recreated for the `majan.*` settings;
/// - the `asas_app` role (cluster-wide, so only if no `majan_app` exists);
/// - references to system tables inside stored definitions (collections,
///   policies, flows, endpoints, dashboards, plugins) and permission rows
///   (`majan_permissions.collection`). History tables
///   (activity, revisions, flow runs) keep what they recorded.
pub async fn migrate(tx: &mut AnyTransaction<'_>) -> laravel::Result<()> {
    tx.query(
        r#"DO $migration$
DECLARE
    r record;
    target text;
    rule text := 'current_setting(''majan.rls_bypass'', true) = ''on'' OR "tenant_id" = NULLIF(current_setting(''majan.tenant_id'', true), '''')::bigint';
BEGIN
    -- Tenant schemas first, so the loops below see their final names.
    FOR r IN SELECT nspname FROM pg_namespace WHERE nspname LIKE 'asas\_tenant\_%' LOOP
        target := 'majan_' || substr(r.nspname, 6);
        IF NOT EXISTS (SELECT 1 FROM pg_namespace WHERE nspname = target) THEN
            EXECUTE format('ALTER SCHEMA %I RENAME TO %I', r.nspname, target);
        END IF;
    END LOOP;

    -- System tables.
    FOR r IN SELECT tablename FROM pg_tables WHERE schemaname = 'public' AND tablename LIKE 'asas\_%' LOOP
        target := 'majan_' || substr(r.tablename, 6);
        IF to_regclass(format('public.%I', target)) IS NULL THEN
            EXECUTE format('ALTER TABLE public.%I RENAME TO %I', r.tablename, target);
        END IF;
    END LOOP;

    -- Sequences and indexes (renaming an index renames its primary key or
    -- unique constraint too).
    FOR r IN
        SELECT n.nspname, c.relname, c.relkind
        FROM pg_class c JOIN pg_namespace n ON n.oid = c.relnamespace
        WHERE c.relkind IN ('S', 'i') AND c.relname LIKE 'asas\_%'
          AND (n.nspname = 'public' OR n.nspname LIKE 'majan\_tenant\_%')
    LOOP
        target := 'majan_' || substr(r.relname, 6);
        IF to_regclass(format('%I.%I', r.nspname, target)) IS NULL THEN
            EXECUTE format(
                'ALTER %s %I.%I RENAME TO %I',
                CASE r.relkind WHEN 'S' THEN 'SEQUENCE' ELSE 'INDEX' END, r.nspname, r.relname, target
            );
        END IF;
    END LOOP;

    -- Remaining constraints (foreign keys, checks).
    FOR r IN
        SELECT n.nspname, t.relname AS tbl, k.conname
        FROM pg_constraint k
        JOIN pg_class t ON t.oid = k.conrelid
        JOIN pg_namespace n ON n.oid = t.relnamespace
        WHERE k.conname LIKE 'asas\_%'
          AND (n.nspname = 'public' OR n.nspname LIKE 'majan\_tenant\_%')
    LOOP
        EXECUTE format(
            'ALTER TABLE %I.%I RENAME CONSTRAINT %I TO %I', r.nspname, r.tbl, r.conname, 'majan_' || substr(r.conname, 6)
        );
    END LOOP;

    -- Tenant isolation reads the renamed settings.
    FOR r IN SELECT schemaname, tablename FROM pg_policies WHERE policyname = 'asas_tenant_isolation' LOOP
        EXECUTE format('DROP POLICY asas_tenant_isolation ON %I.%I', r.schemaname, r.tablename);
        EXECUTE format(
            'CREATE POLICY majan_tenant_isolation ON %I.%I USING (%s) WITH CHECK (%s)',
            r.schemaname, r.tablename, rule, rule
        );
    END LOOP;

    -- Stored definitions that name system tables (for example an image
    -- field pointing at the files table).
    FOR r IN
        SELECT c.table_name, c.column_name, c.data_type
        FROM information_schema.columns c
        WHERE c.table_schema = 'public' AND c.data_type IN ('json', 'jsonb')
          AND c.table_name IN ('majan_collections', 'majan_policies', 'majan_permissions', 'majan_flows',
                               'majan_endpoints', 'majan_dashboards', 'majan_plugins')
    LOOP
        EXECUTE format(
            'UPDATE public.%I SET %I = regexp_replace(%I::text, ''"asas_([a-z0-9_]+)"'', ''"majan_\1"'', ''g'')::%s
             WHERE %I::text ~ ''"asas_[a-z0-9_]+"''',
            r.table_name, r.column_name, r.column_name, r.data_type, r.column_name
        );
    END LOOP;

    -- Permissions name their collection in a text column (for example the
    -- files table); a missed one would silently deny access.
    IF to_regclass('public.majan_permissions') IS NOT NULL THEN
        UPDATE public.majan_permissions SET collection = 'majan_' || substr(collection, 6)
         WHERE collection ~ '^asas_[a-z0-9_]+$';
    END IF;

    -- The role used for Row-Level Security. Roles are cluster-wide: another
    -- database of the same cluster may have renamed it already.
    -- Both exist after restoring a backup from before the rename: give
    -- majan_app the same access here, then drop the old role where possible.
    BEGIN
        IF EXISTS (SELECT 1 FROM pg_roles WHERE rolname = 'asas_app') THEN
            IF NOT EXISTS (SELECT 1 FROM pg_roles WHERE rolname = 'majan_app') THEN
                ALTER ROLE asas_app RENAME TO majan_app;
            ELSE
                FOR r IN SELECT nspname FROM pg_namespace WHERE nspname = 'public' OR nspname LIKE 'majan\_tenant\_%' LOOP
                    EXECUTE format('GRANT USAGE ON SCHEMA %I TO majan_app', r.nspname);
                    EXECUTE format('GRANT SELECT, INSERT, UPDATE, DELETE ON ALL TABLES IN SCHEMA %I TO majan_app', r.nspname);
                    EXECUTE format('GRANT USAGE, SELECT ON ALL SEQUENCES IN SCHEMA %I TO majan_app', r.nspname);
                    EXECUTE format('ALTER DEFAULT PRIVILEGES IN SCHEMA %I GRANT SELECT, INSERT, UPDATE, DELETE ON TABLES TO majan_app', r.nspname);
                    EXECUTE format('ALTER DEFAULT PRIVILEGES IN SCHEMA %I GRANT USAGE, SELECT ON SEQUENCES TO majan_app', r.nspname);
                END LOOP;
                DROP OWNED BY asas_app;
                BEGIN
                    DROP ROLE asas_app;
                EXCEPTION WHEN dependent_objects_still_exist THEN
                    RAISE NOTICE 'asas_app still has grants in another database of this cluster';
                END;
            END IF;
        END IF;
    EXCEPTION WHEN insufficient_privilege THEN
        RAISE NOTICE 'asas_app role not renamed: %', SQLERRM;
    END;
END
$migration$"#,
    )
    .unprepared()
    .await?;
    Ok(())
}
