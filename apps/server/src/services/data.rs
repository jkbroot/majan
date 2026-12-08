//! Use-case: CRUD on dynamic collections with policies, relations, i18n and audit.
//!
//! Handlers stay thin; this service owns the rules (Single Responsibility).
//! Writes return only ids; the row is then read back through the caller's
//! *read* scope, so a write can never leak a field the caller cannot read.

use std::collections::BTreeMap;

use majan_core::ddl::Catalog;
use majan_core::filter::Variables;
use majan_core::graphql::Grant;
use majan_core::i18n::LocaleContext;
use majan_core::permission::{AccessScope, Action, PolicyEngine, Principal, Rule};
use majan_core::ports::{AuditEntry, AuditLog, RecordExecutor, SchemaRepository};
use majan_core::query::{Compiled, Compiler, ReadQuery, Related};
use majan_core::CoreResult;
use serde_json::{Map, Value, json};

use super::engine::Engine;

#[path = "data_collab.rs"]
mod collab;
#[path = "data_batch.rs"]
mod batch;
#[path = "data_workflow.rs"]
mod workflow;
pub use batch::MAX_BATCH;
use crate::http::error;

/// Seals encrypted field values with the application key (`majan_core::sealed`),
/// so the previous keys of a key rotation still open them.
struct AppSealer;

impl majan_core::sealed::Sealer for AppSealer {
    fn seal(&self, plain: &str) -> CoreResult<String> {
        laravel::crypt::encrypt_string(plain)
            .map_err(|_| majan_core::CoreError::InvalidConfig("the application key cannot encrypt values".into()))
    }
}

static SEALER: AppSealer = AppSealer;

/// Opens a sealed value; `None` when no current or previous key opens it.
fn open_sealed(s: &str) -> Option<String> {
    laravel::crypt::decrypt_string(s).ok()
}

pub struct DataService<'a> {
    pub engine: &'a Engine,
    pub principal: Principal,
    pub ip: Option<String>,
    pub locale: Option<String>,
    /// How many flows deep this call is (0 = a direct API request). Event flows
    /// stop triggering past a limit, so flows cannot loop forever.
    pub depth: u8,
}

/// Why a panel extension may not write `payload` to `c`, if it may not:
/// an encrypted field, or rows of another collection through a relation
/// (an object, a list holding objects, or a one-to-many list).
fn extension_refusal(c: &majan_core::schema::Collection, payload: &Map<String, Value>) -> Option<&'static str> {
    for (key, value) in payload {
        let Some(f) = c.find_field(key) else { continue };
        if f.kind == majan_core::schema::FieldType::Encrypted {
            return Some("panel extensions cannot write encrypted fields");
        }
        let nested = value.is_object() || value.as_array().is_some_and(|a| a.iter().any(Value::is_object));
        if let Some(r) = &f.relation
            && (nested || matches!(r, majan_core::schema::Relation::O2m { .. }))
        {
            return Some("panel extensions cannot write related items");
        }
    }
    None
}

/// Everything one request needs, loaded once.
struct Context {
    catalog: Catalog,
    full: bool,
    rules: Vec<Rule>,
    vars: Variables,
    locales: LocaleContext,
    /// The caller's effective access policy ids (workflow transitions).
    policies: Vec<String>,
}

impl DataService<'_> {
    async fn context(&self) -> laravel::Result<Context> {
        let catalog: Catalog = self
            .engine
            .list()
            .await
            .map_err(error::port)?
            .into_iter()
            .map(|c| (c.name.to_string(), c))
            .chain(std::iter::once((majan_core::schema::FILES.to_owned(), majan_core::schema::files_collection())))
            .collect::<BTreeMap<_, _>>();
        let access = super::access::resolve(self.engine, &self.principal, self.ip.as_deref()).await?;
        let vars = Variables {
            current_user: self.principal.id(),
            current_role: Some(self.principal.role().to_owned()),
            ..Default::default()
        };
        let langs = super::settings::effective(self.engine).await?;
        let locales =
            LocaleContext::new(self.locale.as_deref(), langs.locales, &langs.default_locale).map_err(error::core)?;
        Ok(Context {
            catalog,
            full: access.full,
            rules: access.rules,
            vars,
            locales,
            policies: access.policies,
        })
    }

    fn scope(&self, ctx: &Context, collection: &str, action: Action) -> CoreResult<AccessScope> {
        if ctx.full {
            Ok(AccessScope::full())
        } else {
            PolicyEngine::scope(&self.principal, &ctx.rules, collection, action, &ctx.vars)
        }
    }

    /// Runs `f` with a compiler for `name` that can follow relations.
    fn compile(
        &self,
        ctx: &Context,
        name: &str,
        f: impl FnOnce(Compiler<'_>) -> CoreResult<Compiled>,
    ) -> laravel::Result<Compiled> {
        let collection = ctx
            .catalog
            .get(name)
            .ok_or_else(|| error::core(majan_core::CoreError::UnknownCollection(name.to_owned())))?;
        let read = |c: &str| self.scope(ctx, c, Action::Read);
        let related = Related { collections: &ctx.catalog, read_scope: &read };
        let compiler = Compiler::new(&self.engine.dialect, collection)
            .with_locales(ctx.locales.clone())
            .with_related(related)
            .with_sealer(&SEALER);
        f(compiler).map_err(error::core)
    }

    /// Opens the encrypted values of rows read from `name` (and of the
    /// relations they expand).
    /// Flows (`depth > 0`) get `[encrypted]` instead, so values never reach
    /// step outputs, stored runs or outgoing requests.
    fn reveal(&self, ctx: &Context, name: &str, value: &mut Value) {
        if !ctx
            .catalog
            .values()
            .any(|c| majan_core::sealed::fields(c).next().is_some())
        {
            return;
        }
        if self.for_extension() {
            majan_core::sealed::strip(&ctx.catalog, name, value);
            return;
        }
        let mask = |_: &str| Some(majan_core::sealed::MASK.to_owned());
        let open: &dyn Fn(&str) -> Option<String> = if self.depth > 0 { &mask } else { &open_sealed };
        majan_core::sealed::reveal(&ctx.catalog, name, value, open);
    }

    /// True for a direct request from a panel extension (`X-Majan-Extension`).
    /// Flows it starts run as before (`depth > 0`, values masked).
    fn for_extension(&self) -> bool {
        self.depth == 0 && super::panel_extensions::caller().is_some()
    }

    /// Refuses, for a panel extension, writes that touch an encrypted field
    /// or would write rows of another collection through a relation (an
    /// object, or a list holding objects, or a one-to-many list).
    async fn extension_writes(&self, name: &str, payloads: &[&Map<String, Value>]) -> laravel::Result<()> {
        if !self.for_extension() {
            return Ok(());
        }
        let ctx = self.context().await?;
        let Some(c) = ctx.catalog.get(name) else {
            return Ok(());
        };
        match payloads.iter().find_map(|p| extension_refusal(c, p)) {
            Some(why) => Err(laravel::abort_with(403, why)),
            None => Ok(()),
        }
    }

    /// A write payload as the activity log stores it: encrypted values masked.
    fn masked(ctx: &Context, name: &str, payload: &Map<String, Value>) -> Value {
        let mut p = payload.clone();
        if let Some(c) = ctx.catalog.get(name) {
            majan_core::sealed::mask(c, &mut p);
        }
        Value::Object(p)
    }

    /// Opens the encrypted values in a stored revision's data and delta.
    fn reveal_revision(&self, ctx: &Context, name: &str, revision: &mut Value) {
        let Some(c) = ctx.catalog.get(name) else { return };
        if self.for_extension() {
            for key in ["data", "delta"] {
                if let Some(Value::Object(m)) = revision.get_mut(key) {
                    for f in majan_core::sealed::fields(c) {
                        m.remove(f);
                    }
                }
            }
            return;
        }
        let mask = |_: &str| Some(majan_core::sealed::MASK.to_owned());
        let open: &dyn Fn(&str) -> Option<String> = if self.depth > 0 { &mask } else { &open_sealed };
        if let Some(Value::Object(data)) = revision.get_mut("data") {
            majan_core::sealed::open_row(c, data, open);
        }
        if let Some(Value::Object(delta)) = revision.get_mut("delta") {
            for f in majan_core::sealed::fields(c) {
                if let Some(Value::Object(change)) = delta.get_mut(f) {
                    majan_core::sealed::open_row_values(change, open);
                }
            }
        }
    }

    /// The definition of a collection (user or system).
    pub async fn collection(&self, name: &str) -> laravel::Result<majan_core::schema::Collection> {
        let ctx = self.context().await?;
        ctx.catalog.get(name).cloned().ok_or_else(|| laravel::abort_with(404, "unknown collection"))
    }

    /// Whether the caller's policies allow `action` on `name` at all (row
    /// filters still apply when the rows are read or written).
    pub async fn allows(&self, name: &str, action: Action) -> laravel::Result<bool> {
        let ctx = self.context().await?;
        Ok(ctx.full || PolicyEngine::scope(&self.principal, &ctx.rules, name, action, &ctx.vars).is_ok())
    }

    /// A dashboard aggregate, with the same read scope as a list (policies,
    /// row filters).
    pub async fn aggregate(&self, q: &majan_core::dashboard::WidgetQuery) -> laravel::Result<Value> {
        let ctx = self.context().await?;
        if self.for_extension()
            && let Some(c) = ctx.catalog.get(&q.collection)
            && [&q.field, &q.group_by]
                .into_iter()
                .flatten()
                .any(|f| majan_core::sealed::is_encrypted(c, f))
        {
            return Err(laravel::abort_with(
                403,
                "panel extensions cannot read encrypted fields",
            ));
        }
        let scope = self.scope(&ctx, &q.collection, Action::Read).map_err(error::core)?;
        let collection = ctx
            .catalog
            .get(&q.collection)
            .ok_or_else(|| error::core(majan_core::CoreError::UnknownCollection(q.collection.clone())))?;
        let compiled =
            majan_core::dashboard::compile(&self.engine.dialect, collection, q, &scope).map_err(error::core)?;
        self.engine.fetch_json(&compiled).await.map_err(error::port)
    }

    /// The subset of `ids` in `name` the caller can read (row filters applied).
    pub async fn readable_ids(&self, name: &str, ids: &[i64]) -> laravel::Result<Vec<i64>> {
        if ids.is_empty() {
            return Ok(Vec::new());
        }
        let q = ReadQuery {
            fields: Some(vec!["id".into()]),
            filter: Some(json!({ "id": { "_in": ids } })),
            limit: Some(ids.len() as u32),
            ..Default::default()
        };
        let rows = self.rows(name, &q).await?;
        let list = rows.get("data").unwrap_or(&rows);
        Ok(list.as_array().map(|a| a.iter().filter_map(|r| r["id"].as_i64()).collect()).unwrap_or_default())
    }

    /// What the caller may do with each collection. Used to build a caller's
    /// GraphQL schema.
    pub async fn grants(&self) -> laravel::Result<(Catalog, BTreeMap<String, Grant>)> {
        let ctx = self.context().await?;
        let allowed = |name: &str, action: Action| -> Option<AccessScope> {
            if ctx.full {
                return Some(AccessScope::full());
            }
            PolicyEngine::scope(&self.principal, &ctx.rules, name, action, &ctx.vars).ok()
        };
        let grants = ctx
            .catalog
            .keys()
            .map(|name| {
                let grant = Grant {
                    read: allowed(name, Action::Read).map(|s| s.readable_fields),
                    create: allowed(name, Action::Create).is_some(),
                    update: allowed(name, Action::Update).is_some(),
                    delete: allowed(name, Action::Delete).is_some(),
                };
                (name.clone(), grant)
            })
            .collect();
        Ok((ctx.catalog, grants))
    }

    /// What the caller may read, create, update and delete in each
    /// collection, with the fields of each action (for the app panel).
    pub async fn panel_grants(&self) -> laravel::Result<(Catalog, BTreeMap<String, majan_core::panel::Grant>)> {
        let ctx = self.context().await?;
        let fields = |name: &str, action: Action| -> Option<Option<Vec<String>>> {
            if ctx.full {
                return Some(None);
            }
            PolicyEngine::scope(&self.principal, &ctx.rules, name, action, &ctx.vars).ok().map(|s| s.readable_fields)
        };
        let grants = ctx
            .catalog
            .keys()
            .map(|name| {
                let grant = majan_core::panel::Grant {
                    read: fields(name, Action::Read),
                    create: fields(name, Action::Create),
                    update: fields(name, Action::Update),
                    delete: fields(name, Action::Delete).is_some(),
                };
                (name.clone(), grant)
            })
            .collect();
        Ok((ctx.catalog, grants))
    }

    /// The rows of a list read, without the total count.
    pub async fn rows(&self, name: &str, query: &ReadQuery) -> laravel::Result<Value> {
        let ctx = self.context().await?;
        let scope = self.scope(&ctx, name, Action::Read).map_err(error::core)?;
        let rows = self.compile(&ctx, name, |c| c.select(query, &scope))?;
        let mut data = self.engine.fetch_json(&rows).await.map_err(error::port)?;
        self.reveal(&ctx, name, &mut data);
        Ok(data)
    }

    pub async fn list(&self, name: &str, query: &ReadQuery) -> laravel::Result<Value> {
        let ctx = self.context().await?;
        let scope = self.scope(&ctx, name, Action::Read).map_err(error::core)?;
        let rows = self.compile(&ctx, name, |c| c.select(query, &scope))?;
        let total = self.compile(&ctx, name, |c| c.count(query, &scope))?;
        let mut data = self.engine.fetch_json(&rows).await.map_err(error::port)?;
        self.reveal(&ctx, name, &mut data);
        let count = self
            .engine
            .fetch_json(&Compiled { sql: format!("SELECT json_build_array(({}))", total.sql), binds: total.binds })
            .await
            .map_err(error::port)?;
        Ok(json!({ "data": data, "meta": { "total": count.get(0).cloned().unwrap_or(Value::Null) } }))
    }

    pub async fn get(&self, name: &str, id: i64, query: &ReadQuery) -> laravel::Result<Value> {
        let ctx = self.context().await?;
        self.read_one(&ctx, name, id, query).await
    }

    async fn read_one(&self, ctx: &Context, name: &str, id: i64, query: &ReadQuery) -> laravel::Result<Value> {
        let scope = self.scope(ctx, name, Action::Read).map_err(error::core)?;
        let q = self.compile(ctx, name, |c| c.select_by_id(id, query, &scope))?;
        let rows = self.engine.fetch_json(&q).await.map_err(error::port)?;
        let mut item = rows
            .get(0)
            .cloned()
            .ok_or_else(|| laravel::abort_with(404, "not found"))?;
        self.reveal(ctx, name, &mut item);
        Ok(json!({ "data": item }))
    }

    /// System tables (files, users, tokens…) are written by their own endpoints only.
    fn writable(name: &str) -> laravel::Result<()> {
        if majan_core::schema::is_system_collection(name) {
            return Err(laravel::abort_with(403, "system collections are read-only here"));
        }
        Ok(())
    }

    fn first_id(rows: &Value) -> Option<i64> {
        rows.get(0).and_then(|r| r.get("id")).and_then(Value::as_i64)
    }

    pub async fn create(&self, name: &str, payload: &Map<String, Value>) -> laravel::Result<Value> {
        Self::writable(name)?;
        self.extension_writes(name, &[payload]).await?;
        let mut payload = super::flows::before_write(
            self.engine,
            &self.principal,
            name,
            Action::Create,
            None,
            payload.clone(),
            self.depth,
        )
        .await?;
        let ctx = self.context().await?;
        let scope = self.scope(&ctx, name, Action::Create).map_err(error::core)?;
        Self::workflow_create(&ctx, name, &mut payload)?;
        let payload = &payload;
        Self::conditions_met(&ctx, name, payload)?;
        let q = self.compile(&ctx, name, |c| c.insert(payload, &scope))?;
        let rows = self.engine.fetch_json(&q).await.map_err(error::port)?;
        let id = Self::first_id(&rows).ok_or_else(|| laravel::Error::msg("insert returned no id"))?;
        self.audit("create", name, Some(id), Some(Self::masked(&ctx, name, payload)))
            .await;
        let after = self.snapshot(&ctx, name, id).await;
        self.revise(&ctx, name, id, "create", None, after, None).await;
        super::flows::after_write(self.engine, &self.principal, name, Action::Create, id, Value::Object(payload.clone()), self.depth).await;
        super::realtime::items_changed(name, Action::Create, vec![id]).await;
        // The caller may be allowed to create but not to read; then only the id is returned.
        match self.read_one(&ctx, name, id, &ReadQuery::default()).await {
            Ok(v) => Ok(v),
            Err(_) => Ok(json!({ "data": { "id": id } })),
        }
    }

    pub async fn update(&self, name: &str, id: i64, payload: &Map<String, Value>) -> laravel::Result<Value> {
        self.update_as(name, id, payload, None).await
    }

    /// An update; `reverted_from` names the revision it restores, if any.
    async fn update_as(
        &self,
        name: &str,
        id: i64,
        payload: &Map<String, Value>,
        reverted_from: Option<i64>,
    ) -> laravel::Result<Value> {
        Self::writable(name)?;
        self.extension_writes(name, &[payload]).await?;
        let payload = &super::flows::before_write(
            self.engine,
            &self.principal,
            name,
            Action::Update,
            Some(id),
            payload.clone(),
            self.depth,
        )
        .await?;
        let ctx = self.context().await?;
        let scope = self.scope(&ctx, name, Action::Update).map_err(error::core)?;
        self.may_update(&ctx, name, id, &scope, payload).await?;
        let before = self.snapshot(&ctx, name, id).await;
        if let Some(row) = &before {
            let mut merged = row.clone();
            merged.extend(payload.iter().map(|(k, v)| (k.clone(), v.clone())));
            Self::conditions_met(&ctx, name, &merged)?;
        }
        let (scope, moves) = self
            .workflow_update(&ctx, name, id, before.as_ref(), payload, &scope)
            .await?;
        let q = self.compile(&ctx, name, |c| c.update(id, payload, &scope))?;
        let rows = self.engine.fetch_json(&q).await.map_err(error::port)?;
        if Self::first_id(&rows).is_none() {
            if moves && self.read_one(&ctx, name, id, &ReadQuery::default()).await.is_ok() {
                return Err(laravel::abort_with(409, "the item changed state meanwhile; reload it"));
            }
            return Err(laravel::abort_with(404, "not found"));
        }
        self.audit("update", name, Some(id), Some(Self::masked(&ctx, name, payload)))
            .await;
        let after = self.snapshot(&ctx, name, id).await;
        let action = if reverted_from.is_some() { "revert" } else { "update" };
        self.revise(&ctx, name, id, action, before, after, reverted_from)
            .await;
        super::flows::after_write(
            self.engine,
            &self.principal,
            name,
            Action::Update,
            id,
            Value::Object(payload.clone()),
            self.depth,
        )
        .await;
        super::realtime::items_changed(name, Action::Update, vec![id]).await;
        match self.read_one(&ctx, name, id, &ReadQuery::default()).await {
            Ok(v) => Ok(v),
            Err(_) => Ok(json!({ "data": { "id": id } })),
        }
    }

    pub async fn delete(&self, name: &str, id: i64) -> laravel::Result<()> {
        Self::writable(name)?;
        super::flows::before_write(self.engine, &self.principal, name, Action::Delete, Some(id), Map::new(), self.depth).await?;
        let ctx = self.context().await?;
        let scope = self.scope(&ctx, name, Action::Delete).map_err(error::core)?;
        let q = self.compile(&ctx, name, |c| c.delete(id, &scope))?;
        let before = self.snapshot(&ctx, name, id).await;
        if self.engine.execute(&q).await.map_err(error::port)? == 0 {
            return Err(laravel::abort_with(404, "not found"));
        }
        self.audit("delete", name, Some(id), None).await;
        self.revise(&ctx, name, id, "delete", before, None, None).await;
        if let Err(e) = super::versions::delete_item(self.engine, name, id).await {
            tracing::error!(error = %e, "version cleanup failed");
        }
        if let Err(e) = super::comments::delete_item(self.engine, name, id).await {
            tracing::error!(error = %e, "comment cleanup failed");
        }
        if let Err(e) = super::shares::delete_item(self.engine, name, id).await {
            tracing::error!(error = %e, "share cleanup failed");
        }
        super::flows::after_write(self.engine, &self.principal, name, Action::Delete, id, Value::Null, self.depth).await;
        super::realtime::items_changed(name, Action::Delete, vec![id]).await;
        Ok(())
    }

    /// Who acts, as the activity log and revisions name them.
    fn actor(&self) -> String {
        match &self.principal {
            Principal::Admin { id, .. } => format!("admin:{id}"),
            Principal::AppUser { id, .. } => format!("user:{id}"),
            Principal::Public => "public".into(),
            Principal::Service { policy } => format!("flow:{policy}"),
        }
    }

    /// Fields a form condition makes required must have a value
    /// (`majan_core::form::required_missing`).
    fn conditions_met(ctx: &Context, name: &str, values: &Map<String, Value>) -> laravel::Result<()> {
        let missing = ctx.catalog.get(name).and_then(|c| majan_core::form::required_missing(c, values));
        match missing {
            Some(field) => Err(error::core(majan_core::error::CoreError::InvalidValue {
                field: field.to_owned(),
                reason: "required by a condition".into(),
            })),
            None => Ok(()),
        }
    }

    async fn snapshot(&self, ctx: &Context, name: &str, id: i64) -> Option<Map<String, Value>> {
        // Every field of every locale: revisions store what is in the row,
        // whatever the caller may read; readers see them through their own
        // read scope.
        let scope = AccessScope::full();
        let collection = ctx.catalog.get(name)?;
        if majan_core::schema::is_system_collection(name) {
            return None;
        }
        let locales = LocaleContext {
            locale: None,
            ..ctx.locales.clone()
        };
        let q = Compiler::new(&self.engine.dialect, collection)
            .with_locales(locales)
            .select_by_id(id, &ReadQuery::default(), &scope)
            .ok()?;
        let rows = self.engine.fetch_json(&q).await.ok()?;
        let mut row = rows.get(0)?.as_object().cloned()?;
        // Many-to-many links, as the sorted related ids in the junction table.
        for (field, junction, here, there) in majan_core::revision::link_fields(collection) {
            let q = |s: &str| majan_core::dialect::Dialect::quote(&self.engine.dialect, s);
            let sql = format!(
                "SELECT COALESCE(json_agg(t ORDER BY t), '[]'::json) FROM (SELECT DISTINCT {} AS t FROM {} WHERE {} = $1) x",
                q(there),
                q(junction),
                q(here)
            );
            let ids: sqlx::types::Json<Value> = sqlx::query_scalar(sqlx::AssertSqlSafe(sql))
                .bind(id)
                .fetch_one(self.engine.pool())
                .await
                .ok()?;
            row.insert(field.to_owned(), ids.0);
        }
        Some(row)
    }

    /// Stores a revision when something changed. Like the activity log, a
    /// failure is logged and does not undo the write.
    #[allow(clippy::too_many_arguments)]
    async fn revise(
        &self,
        ctx: &Context,
        name: &str,
        id: i64,
        action: &str,
        before: Option<Map<String, Value>>,
        after: Option<Map<String, Value>>,
        reverted_from: Option<i64>,
    ) {
        let mut delta = majan_core::revision::delta(before.as_ref(), after.as_ref());
        // Sealing gives new ciphertext each time: an encrypted value that
        // did not change is no change.
        if let Some(c) = ctx.catalog.get(name) {
            majan_core::sealed::drop_unchanged(c, &mut delta, &open_sealed);
        }
        if delta.is_empty() && action != "delete" && action != "restore" {
            return;
        }
        let Some(data) = after.or(before) else { return };
        let revision = super::revisions::NewRevision {
            collection: name,
            item: id,
            action,
            actor: self.actor(),
            reverted_from,
            data,
            delta,
        };
        if let Err(e) = super::revisions::record(self.engine, revision).await {
            tracing::error!(error = %e, "revision write failed");
        }
    }

    /// Hides what the reader may not read in a stored revision.
    fn shown(revision: &mut Value, scope: &AccessScope) {
        for key in ["data", "delta"] {
            if let Some(m) = revision.get(key).and_then(Value::as_object) {
                let kept = majan_core::revision::visible(m, |f| scope.can_read_field(f));
                revision[key] = Value::Object(kept);
            }
        }
    }

    /// An item's revisions, newest first. The caller must be able to read the
    /// item; each revision shows only the fields the caller may read.
    pub async fn revisions(
        &self,
        name: &str,
        id: i64,
        limit: Option<u32>,
        offset: Option<u32>,
    ) -> laravel::Result<Value> {
        let ctx = self.context().await?;
        let probe = ReadQuery {
            fields: Some(vec!["id".into()]),
            ..Default::default()
        };
        self.read_one(&ctx, name, id, &probe).await?;
        let scope = self.scope(&ctx, name, Action::Read).map_err(error::core)?;
        let limit = limit.unwrap_or(25).clamp(1, majan_core::revision::MAX_PAGE);
        let (mut rows, total) = super::revisions::list(
            self.engine,
            name,
            id,
            limit,
            offset.unwrap_or(0),
        )
        .await
        .map_err(|e| error::port(Box::new(e)))?;
        rows.iter_mut().for_each(|r| {
            Self::shown(r, &scope);
            self.reveal_revision(&ctx, name, r);
        });
        Ok(json!({ "data": rows, "meta": { "total": total } }))
    }

    /// One revision of an item, as `revisions` shows it.
    pub async fn revision(&self, name: &str, id: i64, rev: i64) -> laravel::Result<Value> {
        let ctx = self.context().await?;
        let probe = ReadQuery {
            fields: Some(vec!["id".into()]),
            ..Default::default()
        };
        self.read_one(&ctx, name, id, &probe).await?;
        let scope = self.scope(&ctx, name, Action::Read).map_err(error::core)?;
        let mut row = super::revisions::find(self.engine, name, id, rev)
            .await
            .map_err(|e| error::port(Box::new(e)))?
            .ok_or_else(|| laravel::abort_with(404, "revision not found"))?;
        Self::shown(&mut row, &scope);
        self.reveal_revision(&ctx, name, &mut row);
        Ok(json!({ "data": row }))
    }

    /// Read access to every row of a collection: deleted items are only
    /// in revisions (or hidden rows), so a row filter cannot be checked.
    fn unfiltered_read(&self, ctx: &Context, name: &str) -> laravel::Result<AccessScope> {
        if majan_core::schema::is_system_collection(name) || !ctx.catalog.contains_key(name) {
            return Err(laravel::abort_with(404, "not found"));
        }
        let read = self.scope(ctx, name, Action::Read).map_err(error::core)?;
        if read.row_filter.is_some() {
            return Err(laravel::abort_with(403, "deleted items need read access to every item"));
        }
        Ok(read)
    }

    /// Deleted items of a collection (their latest revision is a delete),
    /// newest first, with the fields the caller may read.
    pub async fn deleted_items(&self, name: &str, limit: Option<u32>, offset: Option<u32>) -> laravel::Result<Value> {
        let ctx = self.context().await?;
        let read = self.unfiltered_read(&ctx, name)?;
        let limit = limit.unwrap_or(25).clamp(1, majan_core::revision::MAX_PAGE);
        let (mut rows, total) = super::revisions::deleted(self.engine, name, limit, offset.unwrap_or(0))
            .await
            .map_err(|e| error::port(Box::new(e)))?;
        rows.iter_mut().for_each(|r| {
            Self::shown(r, &read);
            self.reveal_revision(&ctx, name, r);
        });
        Ok(json!({ "data": rows, "meta": { "total": total } }))
    }

    /// Brings a deleted item back. A collection that keeps deleted rows
    /// clears `deleted_at` (same id, update access needed); otherwise the
    /// stored values are created again as a new item through `create`
    /// (policies, validation and flows apply). Fields that cannot be written
    /// are listed in `meta.skipped`.
    pub async fn restore_deleted(&self, name: &str, rev: i64) -> laravel::Result<Value> {
        Self::writable(name)?;
        if self.for_extension() {
            return Err(laravel::abort_with(403, "panel extensions cannot restore items"));
        }
        let ctx = self.context().await?;
        let read = self.unfiltered_read(&ctx, name)?;
        let row = super::revisions::latest_delete(self.engine, name, rev)
            .await
            .map_err(|e| error::port(Box::new(e)))?
            .ok_or_else(|| laravel::abort_with(404, "no deleted item with this revision"))?;
        let old = row.get("item").and_then(Value::as_i64).ok_or_else(|| laravel::abort_with(404, "not found"))?;
        let collection = ctx.catalog.get(name).ok_or_else(|| laravel::abort_with(404, "unknown collection"))?.clone();
        let mut data = row.get("data").and_then(Value::as_object).cloned().unwrap_or_default();

        if collection.soft_delete {
            let write = self.scope(&ctx, name, Action::Update).map_err(error::core)?;
            let q = self.compile(&ctx, name, |c| c.undelete(old, &write))?;
            if self.engine.execute(&q).await.map_err(error::port)? == 0 {
                return Err(laravel::abort_with(404, "not found"));
            }
            self.audit("restore", name, Some(old), None).await;
            let after = self.snapshot(&ctx, name, old).await;
            self.revise(&ctx, name, old, "restore", Some(data), after, Some(rev)).await;
            super::realtime::items_changed(name, Action::Create, vec![old]).await;
            return Ok(json!({ "data": { "id": old }, "meta": { "skipped": [] } }));
        }

        // Stored ciphertext is written back as plain text and sealed again;
        // a value no key opens is left out.
        for f in majan_core::sealed::fields(&collection) {
            match data.get(f).and_then(Value::as_str).map(open_sealed) {
                Some(Some(plain)) => {
                    data.insert(f.to_owned(), Value::String(plain));
                }
                Some(None) => {
                    data.remove(f);
                }
                None => {}
            }
        }
        data.remove("deleted_at");
        let create = self.scope(&ctx, name, Action::Create).map_err(error::core)?;
        let allowed = |f: &str| read.can_read_field(f) && create.can_read_field(f);
        let (payload, skipped) = majan_core::revision::revert_payload(&collection, &data, &Map::new(), allowed);
        let skipped: Vec<Value> = skipped
            .into_iter()
            .filter(|(f, _)| read.can_read_field(f))
            .map(|(f, why)| json!({ "field": f, "reason": format!("{why:?}").to_lowercase() }))
            .collect();
        let made = self.create(name, &payload).await?;
        let id = made.pointer("/data/id").and_then(Value::as_i64);
        // The old item's trail ends with the restore, so it leaves the list.
        let mut trail = Map::new();
        if let Some(id) = id {
            trail.insert("restored_as".into(), json!({ "from": null, "to": id }));
        }
        let record = super::revisions::NewRevision {
            collection: name,
            item: old,
            action: "restore",
            actor: self.actor(),
            reverted_from: Some(rev),
            data,
            delta: trail,
        };
        if let Err(e) = super::revisions::record(self.engine, record).await {
            tracing::error!(error = %e, "revision write failed");
        }
        self.audit("restore", name, id, Some(json!({ "from": old }))).await;
        Ok(json!({ "data": { "id": id }, "meta": { "skipped": skipped } }))
    }

    /// Writes a revision's values back as an ordinary update (policies,
    /// validation and flows apply). Only fields that still exist, are not
    /// read-only, differ from the item now, and that the caller may read and
    /// update are written; the others are listed in `meta.skipped`.
    pub async fn revert(&self, name: &str, id: i64, rev: i64) -> laravel::Result<Value> {
        Self::writable(name)?;
        if self.for_extension() {
            return Err(laravel::abort_with(403, "panel extensions cannot revert items"));
        }
        let ctx = self.context().await?;
        let probe = ReadQuery {
            fields: Some(vec!["id".into()]),
            ..Default::default()
        };
        self.read_one(&ctx, name, id, &probe).await?;
        let read = self.scope(&ctx, name, Action::Read).map_err(error::core)?;
        let write = self.scope(&ctx, name, Action::Update).map_err(error::core)?;
        let row = super::revisions::find(self.engine, name, id, rev)
            .await
            .map_err(|e| error::port(Box::new(e)))?
            .ok_or_else(|| laravel::abort_with(404, "revision not found"))?;
        let mut target = row.get("data").and_then(Value::as_object).cloned().unwrap_or_default();
        let mut current = self
            .snapshot(&ctx, name, id)
            .await
            .ok_or_else(|| laravel::abort_with(404, "not found"))?;
        let collection = ctx
            .catalog
            .get(name)
            .ok_or_else(|| laravel::abort_with(404, "unknown collection"))?;
        // Compared and written back as plain text, sealed again on write.
        // A stored value no key opens is left out rather than written as null.
        for f in majan_core::sealed::fields(collection) {
            match target.get(f).and_then(Value::as_str).map(open_sealed) {
                Some(Some(plain)) => {
                    target.insert(f.to_owned(), Value::String(plain));
                }
                Some(None) => {
                    target.remove(f);
                }
                None => {}
            }
        }
        majan_core::sealed::open_row(collection, &mut current, &open_sealed);
        let allowed = |f: &str| read.can_read_field(f) && write.can_read_field(f);
        let (payload, skipped) = majan_core::revision::revert_payload(collection, &target, &current, allowed);
        let skipped: Vec<Value> = skipped
            .into_iter()
            .filter(|(f, _)| read.can_read_field(f))
            .map(|(f, why)| json!({ "field": f, "reason": format!("{why:?}").to_lowercase() }))
            .collect();
        if payload.is_empty() {
            if skipped.is_empty() {
                return Err(laravel::abort_with(409, "the item already matches this revision"));
            }
            return Err(laravel::abort_with(
                422,
                "no field of this revision can be written back",
            ));
        }
        let mut out = self.update_as(name, id, &payload, Some(rev)).await?;
        out["meta"] = json!({ "skipped": skipped });
        Ok(out)
    }

    // ---- content versions -------------------------------------------------

    /// A user collection that has versions turned on.
    fn versioned<'c>(ctx: &'c Context, name: &str) -> laravel::Result<&'c majan_core::schema::Collection> {
        ctx.catalog
            .get(name)
            .filter(|c| !majan_core::schema::is_system_collection(name) && c.meta.versioning)
            .ok_or_else(|| laravel::abort_with(404, "this collection has no versions"))
    }

    /// Checks that item `id` of `name` is inside the caller's update scope
    /// and that every field in `fields` may be updated (404 / 403 otherwise).
    /// For system tables written by their own endpoints (files).
    pub async fn require_update(&self, name: &str, id: i64, fields: &[&str]) -> laravel::Result<()> {
        let ctx = self.context().await?;
        let scope = self.probe(&ctx, name, id, Action::Update).await?;
        if !fields.iter().all(|f| scope.can_read_field(f)) {
            return Err(laravel::abort_with(403, "forbidden"));
        }
        Ok(())
    }

    /// Before anything reads the stored row (conditions, workflow): the
    /// fields must be writable and the item inside the update scope, so no
    /// answer depends on rows or values the caller cannot reach.
    async fn may_update(
        &self,
        ctx: &Context,
        name: &str,
        id: i64,
        scope: &AccessScope,
        payload: &Map<String, Value>,
    ) -> laravel::Result<()> {
        scope.check_writable_fields(payload.keys()).map_err(error::core)?;
        self.probe(ctx, name, id, Action::Update).await.map(|_| ())
    }

    /// Checks that the item is inside the caller's scope for `action`.
    async fn probe(&self, ctx: &Context, name: &str, id: i64, action: Action) -> laravel::Result<AccessScope> {
        let scope = self.scope(ctx, name, action).map_err(error::core)?;
        // Only the row filter matters here: a write scope may not list `id`.
        let rows_only = AccessScope { readable_fields: None, ..scope.clone() };
        let probe = ReadQuery { fields: Some(vec!["id".into()]), ..Default::default() };
        let q = self.compile(ctx, name, |c| c.select_by_id(id, &probe, &rows_only))?;
        let rows = self.engine.fetch_json(&q).await.map_err(error::port)?;
        if rows.get(0).is_none() {
            return Err(laravel::abort_with(404, "not found"));
        }
        Ok(scope)
    }

    fn version_shown(version: &mut Value, read: &AccessScope) {
        if let Some(m) = version.get("delta").and_then(Value::as_object) {
            version["delta"] = Value::Object(majan_core::revision::visible(m, |f| read.can_read_field(f)));
        }
    }

    async fn find_version(&self, name: &str, id: i64, key: &str) -> laravel::Result<Value> {
        super::versions::find(self.engine, name, id, key)
            .await
            .map_err(|e| error::port(Box::new(e)))?
            .ok_or_else(|| laravel::abort_with(404, "version not found"))
    }

    /// An item's versions; the caller must be able to read the item.
    pub async fn versions(&self, name: &str, id: i64) -> laravel::Result<Value> {
        let ctx = self.context().await?;
        Self::versioned(&ctx, name)?;
        let read = self.probe(&ctx, name, id, Action::Read).await?;
        let mut rows = super::versions::list(self.engine, name, id)
            .await
            .map_err(|e| error::port(Box::new(e)))?;
        rows.iter_mut().for_each(|v| Self::version_shown(v, &read));
        Ok(json!({ "data": rows }))
    }

    /// One version, and the item as it would read with the version applied.
    pub async fn version(&self, name: &str, id: i64, key: &str, query: &ReadQuery) -> laravel::Result<Value> {
        let ctx = self.context().await?;
        let collection = Self::versioned(&ctx, name)?.clone();
        let read = self.probe(&ctx, name, id, Action::Read).await?;
        let mut version = self.find_version(name, id, key).await?;
        Self::version_shown(&mut version, &read);
        let item = self.read_one(&ctx, name, id, query).await?;
        let item = item.get("data").and_then(Value::as_object).cloned().unwrap_or_default();
        let delta = version.get("delta").and_then(Value::as_object).cloned().unwrap_or_default();
        let shown = majan_core::version::overlay(&collection, &item, &delta);
        Ok(json!({ "data": version, "item": shown }))
    }

    /// Starts an empty version; the caller must be able to update the item.
    pub async fn create_version(&self, name: &str, id: i64, key: &str, label: &str) -> laravel::Result<Value> {
        majan_core::version::check_key(key).map_err(error::core)?;
        majan_core::version::check_name(label).map_err(error::core)?;
        let ctx = self.context().await?;
        Self::versioned(&ctx, name)?;
        self.probe(&ctx, name, id, Action::Update).await?;
        let count = super::versions::count(self.engine, name, id)
            .await
            .map_err(|e| error::port(Box::new(e)))?;
        if count as usize >= majan_core::version::MAX_PER_ITEM {
            return Err(laravel::abort_with(422, format!("an item can have at most {} versions", majan_core::version::MAX_PER_ITEM)));
        }
        let new = super::versions::NewVersion { collection: name, item: id, key, name: label.trim(), author: self.actor() };
        if !super::versions::create(self.engine, new).await.map_err(|e| error::port(Box::new(e)))? {
            return Err(laravel::abort_with(409, "a version with this key exists"));
        }
        self.audit("version_create", name, Some(id), Some(json!({ "key": key }))).await;
        let read = self.scope(&ctx, name, Action::Read).map_err(error::core)?;
        let mut v = self.find_version(name, id, key).await?;
        Self::version_shown(&mut v, &read);
        Ok(json!({ "data": v }))
    }

    /// Saves fields into a version, renames it or (un)schedules it. Saved
    /// values are checked as an update of the item would be, without writing.
    pub async fn save_version(
        &self,
        name: &str,
        id: i64,
        key: &str,
        patch: Option<&Map<String, Value>>,
        label: Option<&str>,
        publish_at: Option<Option<&str>>,
    ) -> laravel::Result<Value> {
        if let Some(p) = patch {
            self.extension_writes(name, &[p]).await?;
        }
        if let Some(l) = label {
            majan_core::version::check_name(l).map_err(error::core)?;
        }
        let ctx = self.context().await?;
        let collection = Self::versioned(&ctx, name)?.clone();
        let write = self.probe(&ctx, name, id, Action::Update).await?;
        let read = self.scope(&ctx, name, Action::Read).map_err(error::core)?;
        let version = self.find_version(name, id, key).await?;
        let delta = match patch {
            Some(p) => {
                let allowed = |f: &str| read.can_read_field(f) && write.can_read_field(f);
                let clean = majan_core::version::clean_patch(&collection, p, allowed).map_err(error::core)?;
                let old = version.get("delta").and_then(Value::as_object).cloned().unwrap_or_default();
                let merged = majan_core::version::merge(&collection, &old, &clean);
                // The same checks as a write (types, rules, languages); never run.
                self.compile(&ctx, name, |c| c.update(id, &merged, &write))?;
                Some(merged)
            }
            None => None,
        };
        if let Some(Some(at)) = publish_at {
            // ISO 8601 only (Postgres also reads words like `tomorrow`).
            let b = at.as_bytes();
            let iso = b.len() >= 16
                && b[..4].iter().all(u8::is_ascii_digit)
                && b[4] == b'-'
                && b[7] == b'-'
                && matches!(b[10], b'T' | b' ');
            if !iso {
                return Err(laravel::abort_with(422, "publish_at is not a date and time (ISO 8601)"));
            }
            let future: Option<bool> = sqlx::query_scalar("SELECT $1::text::timestamptz > now()")
                .bind(at)
                .fetch_one(self.engine.pool())
                .await
                .ok();
            match future {
                Some(true) => {}
                Some(false) => return Err(laravel::abort_with(422, "publish_at must be in the future")),
                None => return Err(laravel::abort_with(422, "publish_at is not a date and time (ISO 8601)")),
            }
        }
        super::versions::update(self.engine, name, id, key, delta.as_ref(), label.map(str::trim), publish_at)
            .await
            .map_err(|e| error::port(Box::new(e)))?;
        self.audit("version_save", name, Some(id), Some(json!({ "key": key, "publish_at": publish_at }))).await;
        let mut v = self.find_version(name, id, key).await?;
        Self::version_shown(&mut v, &read);
        Ok(json!({ "data": v }))
    }

    /// Publishes a version as an ordinary update (policies, validation and
    /// flows apply), then removes it. Fields that cannot be written are
    /// listed in `meta.skipped`.
    pub async fn promote_version(&self, name: &str, id: i64, key: &str) -> laravel::Result<Value> {
        Self::writable(name)?;
        let ctx = self.context().await?;
        let collection = Self::versioned(&ctx, name)?.clone();
        let write = self.probe(&ctx, name, id, Action::Update).await?;
        let read = self.scope(&ctx, name, Action::Read).map_err(error::core)?;
        let version = self.find_version(name, id, key).await?;
        let delta = version.get("delta").and_then(Value::as_object).cloned().unwrap_or_default();
        let current = self.snapshot(&ctx, name, id).await.ok_or_else(|| laravel::abort_with(404, "not found"))?;
        let allowed = |f: &str| read.can_read_field(f) && write.can_read_field(f);
        let (payload, skipped) = majan_core::version::promote_payload(&collection, &delta, &current, allowed);
        let skipped: Vec<Value> = skipped
            .into_iter()
            .filter(|(f, _)| read.can_read_field(f))
            .map(|(f, why)| json!({ "field": f, "reason": format!("{why:?}").to_lowercase() }))
            .collect();
        let mut out = if payload.is_empty() {
            match self.read_one(&ctx, name, id, &ReadQuery::default()).await {
                Ok(v) => v,
                Err(_) => json!({ "data": { "id": id } }),
            }
        } else {
            self.update(name, id, &payload).await?
        };
        super::versions::delete(self.engine, name, id, key)
            .await
            .map_err(|e| error::port(Box::new(e)))?;
        self.audit("version_promote", name, Some(id), Some(json!({ "key": key }))).await;
        out["meta"] = json!({ "skipped": skipped, "promoted": key });
        Ok(out)
    }

    pub async fn delete_version(&self, name: &str, id: i64, key: &str) -> laravel::Result<()> {
        let ctx = self.context().await?;
        Self::versioned(&ctx, name)?;
        self.probe(&ctx, name, id, Action::Update).await?;
        if !super::versions::delete(self.engine, name, id, key)
            .await
            .map_err(|e| error::port(Box::new(e)))?
        {
            return Err(laravel::abort_with(404, "version not found"));
        }
        self.audit("version_delete", name, Some(id), Some(json!({ "key": key }))).await;
        Ok(())
    }

    async fn audit(&self, action: &str, collection: &str, item: Option<i64>, payload: Option<Value>) {
        let actor = self.actor();
        let entry = AuditEntry { actor, action: action.into(), collection: collection.into(), item, ip: self.ip.clone(), payload };
        // Audit failures are logged, never swallowed silently, but do not undo the write.
        if let Err(e) = self.engine.record(entry).await {
            tracing::error!(error = %e, "audit log write failed");
        }
    }
}

#[cfg(test)]
mod extension_tests {
    use super::*;

    #[test]
    fn extensions_never_write_encrypted_fields_or_related_rows() {
        let c: majan_core::schema::Collection = serde_json::from_value(json!({
            "name": "people",
            "fields": [
                {"name": "name", "type": "string"},
                {"name": "secret", "type": "encrypted", "nullable": true},
                {"name": "team", "type": "big_integer", "nullable": true, "relation": {"kind": "m2o", "collection": "teams"}},
                {"name": "tags", "type": "alias", "relation": {"kind": "m2m", "collection": "tags"}},
                {"name": "notes", "type": "alias", "relation": {"kind": "o2m", "collection": "notes", "field": "person"}}
            ]
        }))
        .unwrap();
        let refused = |v: Value| extension_refusal(&c, v.as_object().unwrap());
        assert!(refused(json!({"name": "a", "team": 2, "tags": [1, 2], "unknown": 1})).is_none());
        assert!(refused(json!({"secret": "x"})).unwrap().contains("encrypted"));
        assert!(refused(json!({"secret": null})).is_some(), "clearing it is a write too");
        assert!(refused(json!({"team": {"name": "new"}})).unwrap().contains("related"));
        assert!(refused(json!({"tags": [1, {"label": "new"}]})).is_some());
        assert!(refused(json!({"notes": [1]})).is_some(), "one-to-many lists write other rows");
    }
}
