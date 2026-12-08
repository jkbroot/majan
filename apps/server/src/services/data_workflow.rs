//! Editorial workflow on writes (`majan_core::workflow`), a child module of
//! `data.rs`. The workflow narrows what update policies allow: listed
//! transitions only, policy-bound transitions for their policies, and locked
//! states frozen for everyone without admin access.

use majan_core::filter::{Filter, Op};
use majan_core::permission::{AccessScope, Action};
use majan_core::ports::RecordExecutor;
use majan_core::query::{Compiler, ReadQuery};
use majan_core::workflow::{Actor, Workflow};
use serde_json::{Map, Value, json};

use super::{Context, DataService};
use crate::http::error;

impl DataService<'_> {
    fn workflow_of<'c>(ctx: &'c Context, name: &str) -> Option<&'c Workflow> {
        ctx.catalog.get(name).and_then(|c| c.meta.workflow.as_ref())
    }

    fn wf_actor(ctx: &Context) -> Actor<'_> {
        Actor {
            full: ctx.full,
            policies: &ctx.policies,
        }
    }

    /// New items start in the workflow's initial state.
    pub(super) fn workflow_create(ctx: &Context, name: &str, payload: &mut Map<String, Value>) -> laravel::Result<()> {
        match Self::workflow_of(ctx, name) {
            Some(w) => w.on_create(payload, Self::wf_actor(ctx)).map_err(error::core),
            None => Ok(()),
        }
    }

    /// Checks an update against the workflow and returns the scope to write
    /// with. When the item changes state, the write only matches while the
    /// stored state is still the one checked here, so concurrent moves cannot
    /// both pass. `stored` is `None` when the row could not be read: then an
    /// item under a workflow is not found. Nothing is said about an item's
    /// state before it is known to be inside the caller's update scope.
    pub(super) async fn workflow_update(
        &self,
        ctx: &Context,
        name: &str,
        id: i64,
        stored: Option<&Map<String, Value>>,
        change: &Map<String, Value>,
        scope: &AccessScope,
    ) -> laravel::Result<(AccessScope, bool)> {
        let Some(w) = Self::workflow_of(ctx, name) else {
            return Ok((scope.clone(), false));
        };
        let not_found = || laravel::abort_with(404, "not found");
        let stored = stored.ok_or_else(not_found)?;
        if !self.in_scope(ctx, name, id, scope).await? {
            return Err(not_found());
        }
        let sort = ctx.catalog.get(name).and_then(|c| c.meta.sort.as_deref());
        // The lock compares the change with the stored row: only fields the
        // caller may read take part (others always count as an edit), so a
        // refusal never tells the value of an unreadable field.
        let read = self.scope(ctx, name, Action::Read).map_err(error::core)?;
        let seen: Map<String, Value> = stored
            .iter()
            .filter(|(k, _)| **k == w.field.to_string() || read.can_read_field(k))
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect();
        if !w
            .on_update(&seen, change, Self::wf_actor(ctx), sort)
            .map_err(error::core)?
        {
            return Ok((scope.clone(), false));
        }
        let field = w.field.to_string();
        let guard = match stored.get(&field) {
            None | Some(Value::Null) => Filter::Cond {
                field,
                op: Op::Null,
                value: Value::Bool(true),
            },
            Some(v) => Filter::Cond {
                field,
                op: Op::Eq,
                value: v.clone(),
            },
        };
        let mut scope = scope.clone();
        scope.row_filter = Some(match scope.row_filter.take() {
            Some(f) => Filter::And(vec![f, guard]),
            None => guard,
        });
        Ok((scope, true))
    }

    /// Whether item `id` is inside `scope`. Only the row filter matters: an
    /// update scope's field list rarely names `id`, and a read through it
    /// would refuse the `id` filter itself.
    async fn in_scope(&self, ctx: &Context, name: &str, id: i64, scope: &AccessScope) -> laravel::Result<bool> {
        let collection = ctx
            .catalog
            .get(name)
            .ok_or_else(|| error::core(majan_core::CoreError::UnknownCollection(name.to_owned())))?;
        let rows_only = AccessScope {
            readable_fields: None,
            ..scope.clone()
        };
        let probe = ReadQuery {
            fields: Some(vec!["id".into()]),
            ..Default::default()
        };
        let q = Compiler::new(&self.engine.dialect, collection)
            .with_locales(ctx.locales.clone())
            .select_by_id(id, &probe, &rows_only)
            .map_err(error::core)?;
        let rows = self.engine.fetch_json(&q).await.map_err(error::port)?;
        Ok(rows.get(0).is_some())
    }

    /// `GET …/items/{c}/{id}/workflow`: the item's state and the transitions
    /// the caller may take from it. Needs read access to the state field.
    pub async fn workflow(&self, name: &str, id: i64) -> laravel::Result<Value> {
        let ctx = self.context().await?;
        let w =
            Self::workflow_of(&ctx, name).ok_or_else(|| laravel::abort_with(404, "this collection has no workflow"))?;
        let field = w.field.to_string();
        let read = self.scope(&ctx, name, Action::Read).map_err(error::core)?;
        if !read.can_read_field(&field) {
            return Err(laravel::abort_with(403, "forbidden"));
        }
        let probe = ReadQuery {
            fields: Some(vec!["id".into(), field.clone()]),
            ..Default::default()
        };
        let row = self.read_one(&ctx, name, id, &probe).await?;
        let stored = row.get("data").and_then(|d| d.get(&field));
        let state = w.state_of(stored);
        // A transition is offered only to callers who may also update the item.
        let can_update = self
            .scope(&ctx, name, Action::Update)
            .is_ok_and(|s| s.can_read_field(&field));
        let transitions: Vec<Value> = if can_update {
            w.available(stored, Self::wf_actor(&ctx))
                .into_iter()
                .map(|t| json!({ "to": t.to, "labels": t.labels }))
                .collect()
        } else {
            vec![]
        };
        Ok(json!({ "data": {
            "field": field,
            "state": state.value,
            "locked": state.locked,
            "transitions": transitions,
        }}))
    }
}
