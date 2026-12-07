//! Writes of many items at once: all or nothing.
//!
//! Every item goes through the same checks as a single write, in this order:
//! blocking flows (`before_write`), policies and conditions, then the SQL is
//! compiled. Only when every item passed are the statements run, in one
//! transaction; a row that turns out to be missing or out of scope rolls
//! everything back. Audit, revisions, `after_write` flows and realtime
//! events follow the commit, as for single writes.

use majan_core::permission::Action;
use majan_core::query::{Compiled, ReadQuery};
use serde_json::{Map, Value, json};

use super::super::engine::BatchStep;
use super::DataService;
use crate::http::error;

/// Items one request may write.
pub const MAX_BATCH: usize = 100;

fn check_size(n: usize) -> laravel::Result<()> {
    if n == 0 {
        return Err(laravel::abort_with(422, "send at least one item"));
    }
    if n > MAX_BATCH {
        return Err(laravel::abort_with(
            422,
            format!("at most {MAX_BATCH} items per request"),
        ));
    }
    Ok(())
}

/// Unique keys in the order given.
fn unique(keys: &[i64]) -> laravel::Result<Vec<i64>> {
    // The size first: the check below must never run on a huge list.
    check_size(keys.len())?;
    let mut seen = std::collections::HashSet::with_capacity(keys.len());
    for k in keys {
        if !seen.insert(*k) {
            return Err(laravel::abort_with(422, format!("key {k} is listed twice")));
        }
    }
    Ok(keys.to_vec())
}

impl DataService<'_> {
    async fn run_batch(&self, steps: &[BatchStep<'_>], keys: Option<&[i64]>) -> laravel::Result<Vec<Value>> {
        match self.engine.write_batch(steps).await.map_err(error::port)? {
            Ok(out) => Ok(out),
            Err(i) => Err(match keys {
                Some(k) => laravel::abort_with(404, format!("item {} not found; nothing was changed", k[i])),
                None => laravel::abort_with(422, format!("item {i} was not written; nothing was changed")),
            }),
        }
    }

    /// Reads back what was written; items the caller may not read come back
    /// as their id only.
    async fn read_back(&self, name: &str, ids: &[i64]) -> laravel::Result<Value> {
        let ctx = self.context().await?;
        let mut out = Vec::with_capacity(ids.len());
        for id in ids {
            out.push(match self.read_one(&ctx, name, *id, &ReadQuery::default()).await {
                Ok(v) => v.get("data").cloned().unwrap_or_else(|| json!({ "id": id })),
                Err(_) => json!({ "id": id }),
            });
        }
        Ok(json!({ "data": out }))
    }

    /// Creates every item or none.
    pub async fn create_many(&self, name: &str, items: &[Map<String, Value>]) -> laravel::Result<Value> {
        Self::writable(name)?;
        check_size(items.len())?;
        self.extension_writes(name, &items.iter().collect::<Vec<_>>()).await?;
        let mut payloads = Vec::with_capacity(items.len());
        for p in items {
            payloads.push(
                super::super::flows::before_write(
                    self.engine,
                    &self.principal,
                    name,
                    Action::Create,
                    None,
                    p.clone(),
                    self.depth,
                )
                .await?,
            );
        }
        let ctx = self.context().await?;
        if ctx.tenancy && super::super::tenancy::scope() == Some(super::super::tenancy::Scope::Platform) {
            return Err(laravel::abort_with(422, "choose a tenant to create items (X-Tenant)"));
        }
        let scope = self.scope(&ctx, name, Action::Create).map_err(error::core)?;
        for (i, p) in payloads.iter_mut().enumerate() {
            Self::workflow_create(&ctx, name, p).map_err(|e| at(i, e))?;
        }
        let mut compiled: Vec<Compiled> = Vec::with_capacity(payloads.len());
        for (i, p) in payloads.iter().enumerate() {
            Self::conditions_met(&ctx, name, p).map_err(|e| at(i, e))?;
            compiled.push(
                self.compile(&ctx, name, |c| c.insert(p, &scope))
                    .map_err(|e| at(i, e))?,
            );
        }
        let steps: Vec<BatchStep<'_>> = compiled.iter().map(BatchStep::Rows).collect();
        let rows = self.run_batch(&steps, None).await?;
        let ids: Vec<i64> = rows
            .iter()
            .map(Self::first_id)
            .collect::<Option<_>>()
            .ok_or_else(|| laravel::Error::msg("insert returned no id"))?;
        for (id, p) in ids.iter().zip(&payloads) {
            self.audit("create", name, Some(*id), Some(Self::masked(&ctx, name, p)))
                .await;
            let after = self.snapshot(&ctx, name, *id).await;
            let tenant = self.revision_tenant(&ctx, name, *id).await;
            self.revise(&ctx, name, *id, "create", tenant, None, after, None).await;
            super::super::flows::after_write(
                self.engine,
                &self.principal,
                name,
                Action::Create,
                *id,
                Value::Object(p.clone()),
                self.depth,
            )
            .await;
        }
        super::super::realtime::items_changed(name, Action::Create, ids.clone()).await;
        self.read_back(name, &ids).await
    }

    /// Applies the same change to every listed item, or to none.
    pub async fn update_many(&self, name: &str, keys: &[i64], payload: &Map<String, Value>) -> laravel::Result<Value> {
        let keys = unique(keys)?;
        let changes: Vec<(i64, Map<String, Value>)> = keys.iter().map(|k| (*k, payload.clone())).collect();
        self.update_each(name, &changes).await
    }

    /// Sets the collection's sort field so `keys` come in the given order.
    /// The listed items keep the positions they hold between them (their
    /// current values, sorted); items without a value go after the others.
    /// Every write is an ordinary update checked against update policies.
    pub async fn reorder(&self, name: &str, keys: &[i64]) -> laravel::Result<Value> {
        let keys = unique(keys)?;
        let ctx = self.context().await?;
        let field = ctx
            .catalog
            .get(name)
            .and_then(|c| c.meta.sort.clone())
            .ok_or_else(|| laravel::abort_with(422, "this collection has no sort field"))?;
        // Reading first: an item the caller cannot read is not found.
        let read = ReadQuery {
            fields: Some(vec!["id".into(), field.clone()]),
            ..ReadQuery::default()
        };
        let mut slots = Vec::with_capacity(keys.len());
        for id in &keys {
            let row = self.read_one(&ctx, name, *id, &read).await?;
            if let Some(v) = row.get("data").and_then(|d| d.get(&field)).and_then(Value::as_i64) {
                slots.push(v);
            }
        }
        slots.sort_unstable();
        slots.dedup();
        let mut next = slots.last().copied().unwrap_or(0);
        while slots.len() < keys.len() {
            next += 1;
            slots.push(next);
        }
        let changes: Vec<(i64, Map<String, Value>)> = keys
            .iter()
            .zip(slots)
            .map(|(k, v)| {
                let mut m = Map::new();
                m.insert(field.clone(), Value::from(v));
                (*k, m)
            })
            .collect();
        self.update_each(name, &changes).await
    }

    /// Updates each listed item with its own change, all or nothing.
    pub async fn update_each(&self, name: &str, changes: &[(i64, Map<String, Value>)]) -> laravel::Result<Value> {
        Self::writable(name)?;
        let keys: Vec<i64> = changes.iter().map(|(k, _)| *k).collect();
        let keys = unique(&keys)?;
        self.extension_writes(name, &changes.iter().map(|(_, p)| p).collect::<Vec<_>>())
            .await?;
        let mut payloads = Vec::with_capacity(changes.len());
        for (id, payload) in changes {
            payloads.push(
                super::super::flows::before_write(
                    self.engine,
                    &self.principal,
                    name,
                    Action::Update,
                    Some(*id),
                    payload.clone(),
                    self.depth,
                )
                .await?,
            );
        }
        let ctx = self.context().await?;
        let scope = self.scope(&ctx, name, Action::Update).map_err(error::core)?;
        let mut compiled = Vec::with_capacity(keys.len());
        let mut before = Vec::with_capacity(keys.len());
        for (id, p) in keys.iter().zip(&payloads) {
            let tenant = self.revision_tenant(&ctx, name, *id).await;
            self.may_update(&ctx, name, *id, &scope, p)
                .await
                .map_err(|e| at_key(*id, e))?;
            let row = self.snapshot(&ctx, name, *id).await;
            if let Some(row) = &row {
                let mut merged = row.clone();
                merged.extend(p.iter().map(|(k, v)| (k.clone(), v.clone())));
                Self::conditions_met(&ctx, name, &merged).map_err(|e| at_key(*id, e))?;
            }
            // A state move only matches while the state is the one checked.
            let (guarded, _) = self
                .workflow_update(&ctx, name, *id, row.as_ref(), p, &scope)
                .await
                .map_err(|e| at_key(*id, e))?;
            compiled.push(self.compile(&ctx, name, |c| c.update(*id, p, &guarded))?);
            before.push((tenant, row));
        }
        let steps: Vec<BatchStep<'_>> = compiled.iter().map(BatchStep::Rows).collect();
        self.run_batch(&steps, Some(&keys)).await?;
        for ((id, p), (tenant, row)) in keys.iter().zip(&payloads).zip(before) {
            self.audit("update", name, Some(*id), Some(Self::masked(&ctx, name, p)))
                .await;
            let after = self.snapshot(&ctx, name, *id).await;
            self.revise(&ctx, name, *id, "update", tenant, row, after, None).await;
            super::super::flows::after_write(
                self.engine,
                &self.principal,
                name,
                Action::Update,
                *id,
                Value::Object(p.clone()),
                self.depth,
            )
            .await;
        }
        super::super::realtime::items_changed(name, Action::Update, keys.clone()).await;
        self.read_back(name, &keys).await
    }

    /// Deletes every listed item, or none.
    pub async fn delete_many(&self, name: &str, keys: &[i64]) -> laravel::Result<()> {
        Self::writable(name)?;
        let keys = unique(keys)?;
        for id in &keys {
            super::super::flows::before_write(
                self.engine,
                &self.principal,
                name,
                Action::Delete,
                Some(*id),
                Map::new(),
                self.depth,
            )
            .await?;
        }
        let ctx = self.context().await?;
        let scope = self.scope(&ctx, name, Action::Delete).map_err(error::core)?;
        let mut compiled = Vec::with_capacity(keys.len());
        let mut before = Vec::with_capacity(keys.len());
        for id in &keys {
            compiled.push(self.compile(&ctx, name, |c| c.delete(*id, &scope))?);
            let tenant = self.revision_tenant(&ctx, name, *id).await;
            before.push((tenant, self.snapshot(&ctx, name, *id).await));
        }
        let steps: Vec<BatchStep<'_>> = compiled.iter().map(BatchStep::Count).collect();
        self.run_batch(&steps, Some(&keys)).await?;
        for (id, (tenant, row)) in keys.iter().zip(before) {
            self.audit("delete", name, Some(*id), None).await;
            self.revise(&ctx, name, *id, "delete", tenant, row, None, None).await;
            if let Err(e) = super::super::versions::delete_item(self.engine, tenant, name, *id).await {
                tracing::error!(error = %e, "version cleanup failed");
            }
            if let Err(e) = super::super::comments::delete_item(self.engine, tenant, name, *id).await {
                tracing::error!(error = %e, "comment cleanup failed");
            }
            if let Err(e) = super::super::shares::delete_item(self.engine, tenant, name, *id).await {
                tracing::error!(error = %e, "share cleanup failed");
            }
            super::super::flows::after_write(
                self.engine,
                &self.principal,
                name,
                Action::Delete,
                *id,
                Value::Null,
                self.depth,
            )
            .await;
        }
        super::super::realtime::items_changed(name, Action::Delete, keys.clone()).await;
        Ok(())
    }
}

/// Names the item a check failed on.
fn at(i: usize, e: laravel::Error) -> laravel::Error {
    prefix(format!("item {i}"), e)
}

fn at_key(id: i64, e: laravel::Error) -> laravel::Error {
    prefix(format!("item {id}"), e)
}

fn prefix(what: String, e: laravel::Error) -> laravel::Error {
    let status = e.status().as_u16();
    if status >= 500 {
        return e;
    }
    laravel::abort_with(status, format!("{what}: {e}"))
}
