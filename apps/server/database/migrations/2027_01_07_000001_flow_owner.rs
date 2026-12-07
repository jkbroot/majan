use laravel::db::AnyTransaction;

/// Flows owned by a tenant (NULL: base flows of the platform). Keys are
/// unique per owner; runs record the owner of the flow they run, so a run
/// always resumes the same flow and is listed only to its owner.
pub async fn migrate(tx: &mut AnyTransaction<'_>) -> laravel::Result<()> {
    tx.query(
        "ALTER TABLE majan_flows ADD COLUMN tenant_id BIGINT NULL;
         DO $$
         DECLARE c text;
         BEGIN
           FOR c IN SELECT conname FROM pg_constraint WHERE conrelid = 'majan_flows'::regclass AND contype = 'u' LOOP
             EXECUTE format('ALTER TABLE majan_flows DROP CONSTRAINT %I', c);
           END LOOP;
         END $$;
         CREATE UNIQUE INDEX majan_flows_owner_key_unique ON majan_flows ((coalesce(tenant_id, 0)), key);
         ALTER TABLE majan_flow_runs ADD COLUMN tenant_id BIGINT NULL;
         CREATE INDEX majan_flow_runs_owner_idx ON majan_flow_runs (tenant_id, flow_key, id DESC);",
    )
    .unprepared()
    .await?;
    Ok(())
}
