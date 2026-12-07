//! Flow runtime.
//!
//! Two ways to run a flow, sharing the same step code:
//! - **durable**: every step is saved to `majan_flow_runs`, so a run survives
//!   restarts, can wait for days (`delay`) or for a human (`wait_for_approval`),
//!   and can be retried from the failed step;
//! - **inline**: runs to completion inside the request (blocking event flows,
//!   `run_flow`, `for_each`, parallel branches). Inline runs cannot pause.
//!
//! The transition logic (`majan_core::flow::next_step`), templates and validation
//! are pure and tested in `majan_core`; this module performs the side effects.

use std::future::Future;
use std::net::IpAddr;
use std::pin::Pin;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use majan_core::filter::{self, Filter};
use majan_core::flow::{self, Flow, Next, Operation, StepResult, Trigger};
use majan_core::permission::{Action, Principal};
use majan_core::query::ReadQuery;
use futures::StreamExt;
use laravel::http::client;
use laravel::time::ToSpan;
use laravel::task;
use serde::Serialize;
use serde_json::{Map, Value, json};
use sqlx::Row;

use super::data::DataService;
use super::engine::Engine;
use super::{messaging, notifications, script};

type BoxFut<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

/// Flows calling flows (and writes triggering event flows) stop at this depth.
pub const MAX_DEPTH: u8 = 4;
const MAX_STEPS: usize = 1_000;
const INLINE_MAX_WAIT_MS: u64 = 10_000;

fn db(e: sqlx::Error) -> laravel::Error {
    laravel::Error::msg(e.to_string())
}

fn now_secs() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0)
}

// ---- storage --------------------------------------------------------------

#[derive(Debug, Clone)]
pub struct FlowRecord {
    pub flow: Flow,
    pub secret: Option<String>,
}

pub async fn load_all(engine: &Engine) -> laravel::Result<Vec<FlowRecord>> {
    let rows = sqlx::query("SELECT definition, secret FROM majan_flows ORDER BY key").fetch_all(engine.pool()).await.map_err(db)?;
    let mut out = Vec::new();
    for r in rows {
        let def: sqlx::types::Json<Flow> = r.try_get("definition").map_err(db)?;
        out.push(FlowRecord { flow: def.0, secret: r.try_get("secret").map_err(db)? });
    }
    Ok(out)
}

pub async fn load(engine: &Engine, key: &str) -> laravel::Result<Option<FlowRecord>> {
    let row = sqlx::query("SELECT definition, secret FROM majan_flows WHERE key = $1").bind(key).fetch_optional(engine.pool()).await.map_err(db)?;
    match row {
        Some(r) => {
            let def: sqlx::types::Json<Flow> = r.try_get("definition").map_err(db)?;
            Ok(Some(FlowRecord { flow: def.0, secret: r.try_get("secret").map_err(db)? }))
        }
        None => Ok(None),
    }
}

/// Validates and stores a new version of a flow under `key`. Plugin steps
/// must name an installed plugin operation.
pub async fn save(engine: &Engine, key: &str, mut flow: Flow) -> laravel::Result<Flow> {
    majan_core::ident::Ident::parse(key).map_err(crate::http::error::core)?;
    flow.id = key.to_owned();
    let current: Option<i32> =
        sqlx::query_scalar("SELECT version FROM majan_flows WHERE key = $1").bind(key).fetch_optional(engine.pool()).await.map_err(db)?;
    flow.version = current.map_or(1, |v| v as u32 + 1);
    flow.validate().map_err(crate::http::error::core)?;
    for node in flow.nodes.values() {
        if let Operation::Plugin { plugin, operation, .. } = &node.operation {
            super::plugins::require_operation(engine, plugin, operation).await?;
        }
    }
    let mut secret = [0u8; 24];
    rand::RngCore::fill_bytes(&mut rand::rng(), &mut secret);
    sqlx::query(
        "INSERT INTO majan_flows (key, definition, version, secret, created_at, updated_at) VALUES ($1, $2, $3, $4, now(), now())
         ON CONFLICT (key) DO UPDATE SET definition = $2, version = $3, updated_at = now()",
    )
    .bind(key)
    .bind(sqlx::types::Json(&flow))
    .bind(flow.version as i32)
    .bind(hex::encode(secret))
    .execute(engine.pool())
    .await
    .map_err(db)?;
    Ok(flow)
}

/// One executed step, kept in the run's history.
#[derive(Debug, Clone, Serialize, serde::Deserialize)]
pub struct StepLog {
    pub node: String,
    pub status: String,
    #[serde(default)]
    pub output: Value,
    #[serde(default)]
    pub error: Option<String>,
    pub attempt: u8,
    pub ms: u64,
    pub at: i64,
}

/// In-memory state of a run.
#[derive(Debug, Clone)]
pub struct RunState {
    pub id: Option<i64>,
    pub flow: Flow,
    pub principal: Principal,
    pub depth: u8,
    pub ctx: Value,
    pub current: Option<String>,
    pub attempt: u8,
    pub steps: Vec<StepLog>,
    pub status: &'static str,
    pub waiting_for: Option<&'static str>,
    pub resume_at: Option<i64>,
    pub error: Option<String>,
}

impl RunState {
    pub fn new(flow: Flow, trigger: Value, principal: Principal, depth: u8) -> Self {
        let ctx = json!({
            "$trigger": trigger,
            "$accountability": principal,
            "$vars": {},
            "$last": null,
            // Shared installs: the tenant the run works in, restored on resume.
            "$tenant": super::tenancy::scope(),
        });
        let current = Some(flow.start.clone());
        Self { id: None, flow, principal, depth, ctx, current, attempt: 0, steps: vec![], status: "running", waiting_for: None, resume_at: None, error: None }
    }

    fn output(&self) -> Value {
        self.ctx.get("$last").cloned().unwrap_or(Value::Null)
    }
}

/// Keeps stored step outputs small.
fn clip(v: &Value) -> Value {
    let s = v.to_string();
    if s.len() <= 16_384 { v.clone() } else { json!({"truncated": true, "preview": s.chars().take(2_000).collect::<String>()}) }
}

async fn insert_run(engine: &Engine, s: &RunState) -> laravel::Result<i64> {
    sqlx::query_scalar(
        "INSERT INTO majan_flow_runs (flow_key, flow_version, status, context, steps, current_node, depth, created_at, updated_at)
         VALUES ($1, $2, $3, $4, $5, $6, $7, now(), now()) RETURNING id",
    )
    .bind(&s.flow.id)
    .bind(s.flow.version as i32)
    .bind(s.status)
    .bind(sqlx::types::Json(&s.ctx))
    .bind(sqlx::types::Json(&s.steps))
    .bind(&s.current)
    .bind(s.depth as i32)
    .fetch_one(engine.pool())
    .await
    .map_err(db)
}

async fn save_run(engine: &Engine, s: &RunState) -> laravel::Result<()> {
    let Some(id) = s.id else { return Ok(()) };
    sqlx::query(
        "UPDATE majan_flow_runs SET status = $2, context = $3, steps = $4, current_node = $5, attempt = $6, waiting_for = $7,
           resume_at = CASE WHEN $8::bigint IS NULL THEN NULL ELSE to_timestamp($8::bigint) END,
           output = $9, error = $10, updated_at = now() WHERE id = $1",
    )
    .bind(id)
    .bind(s.status)
    .bind(sqlx::types::Json(&s.ctx))
    .bind(sqlx::types::Json(&s.steps))
    .bind(&s.current)
    .bind(s.attempt as i32)
    .bind(s.waiting_for)
    .bind(s.resume_at)
    .bind(sqlx::types::Json(clip(&s.output())))
    .bind(&s.error)
    .execute(engine.pool())
    .await
    .map_err(db)?;
    Ok(())
}

/// Loads a stored run (to resume it). The flow definition is the stored latest;
/// runs record the version they started with for auditing.
pub async fn load_run(engine: &Engine, id: i64) -> laravel::Result<Option<RunState>> {
    let row = sqlx::query("SELECT flow_key, context, steps, current_node, attempt, depth FROM majan_flow_runs WHERE id = $1")
        .bind(id)
        .fetch_optional(engine.pool())
        .await
        .map_err(db)?;
    let Some(r) = row else { return Ok(None) };
    let key: String = r.try_get("flow_key").map_err(db)?;
    let Some(rec) = load(engine, &key).await? else { return Ok(None) };
    let ctx: sqlx::types::Json<Value> = r.try_get("context").map_err(db)?;
    let steps: sqlx::types::Json<Vec<StepLog>> = r.try_get("steps").map_err(db)?;
    let principal: Principal = serde_json::from_value(ctx.0.get("$accountability").cloned().unwrap_or(Value::Null)).unwrap_or(Principal::Public);
    let attempt: i32 = r.try_get("attempt").map_err(db)?;
    let depth: i32 = r.try_get("depth").map_err(db)?;
    Ok(Some(RunState {
        id: Some(id),
        flow: rec.flow,
        principal,
        depth: depth.clamp(0, 255) as u8,
        ctx: ctx.0,
        current: r.try_get("current_node").map_err(db)?,
        attempt: attempt.clamp(0, 255) as u8,
        steps: steps.0,
        status: "running",
        waiting_for: None,
        resume_at: None,
        error: None,
    }))
}

// ---- execution --------------------------------------------------------------

/// What a step asked the runner to do besides moving on.
enum Outcome {
    Done(StepResult),
    /// Pause the run; `next` is where to continue when resumed.
    Pause { waiting_for: &'static str, resume_at: Option<i64>, next: Option<String> },
}

#[derive(Clone, Copy, PartialEq)]
enum Mode {
    Durable,
    Inline,
}

/// Runs a top-level run (not a branch) and counts its outcome in the metrics.
async fn tracked(engine: &Engine, s: &mut RunState, mode: Mode) -> laravel::Result<()> {
    let result = advance(engine, s, mode).await;
    super::observability::flow_finished(s.status, result.is_ok());
    result
}

/// Runs the flow from `s.current` until it finishes, fails or pauses.
fn advance<'a>(engine: &'a Engine, s: &'a mut RunState, mode: Mode) -> BoxFut<'a, laravel::Result<()>> {
    Box::pin(async move {
        while let Some(node_id) = s.current.clone() {
            if s.steps.len() >= MAX_STEPS {
                s.status = "failed";
                s.error = Some("the run executed too many steps".into());
                break;
            }
            let Some(node) = s.flow.nodes.get(&node_id).cloned() else {
                s.status = "failed";
                s.error = Some(format!("unknown step `{node_id}`"));
                break;
            };
            let started = Instant::now();
            let outcome = run_step(engine, s, &node_id, &node.operation, node.timeout_ms, mode).await;
            let ms = started.elapsed().as_millis() as u64;
            let result = match outcome {
                Ok(Outcome::Pause { waiting_for, resume_at, next }) => {
                    if mode == Mode::Inline {
                        StepResult::Failed { error: "this step cannot pause here (inline run)".into(), attempt: s.attempt + 1 }
                    } else {
                        s.steps.push(StepLog { node: node_id.clone(), status: "waiting".into(), output: Value::Null, error: None, attempt: s.attempt + 1, ms, at: now_secs() });
                        s.status = "waiting";
                        s.waiting_for = Some(waiting_for);
                        s.resume_at = resume_at;
                        if waiting_for == "delay" {
                            s.current = next;
                        }
                        save_run(engine, s).await?;
                        if waiting_for == "approval" {
                            notify_approvers(engine, s, &node.operation).await;
                        }
                        return Ok(());
                    }
                }
                Ok(Outcome::Done(r)) => r,
                Err(e) => StepResult::Failed { error: e.to_string(), attempt: s.attempt + 1 },
            };
            let (status, output, error) = match &result {
                StepResult::Ok(v) => ("ok", v.clone(), None),
                StepResult::Matched(m) => (if *m { "matched" } else { "not_matched" }, Value::Bool(*m), None),
                StepResult::Branch(b) => ("branch", Value::String(b.clone()), None),
                StepResult::Failed { error, .. } => ("failed", Value::Null, Some(error.clone())),
            };
            s.steps.push(StepLog { node: node_id.clone(), status: status.into(), output: clip(&output), error, attempt: s.attempt + 1, ms, at: now_secs() });
            if let StepResult::Ok(v) = &result {
                s.ctx[&node_id] = v.clone();
                s.ctx["$last"] = v.clone();
            }
            match flow::next_step(&s.flow, &node_id, &result) {
                Next::Run(n) => {
                    s.current = Some(n);
                    s.attempt = 0;
                }
                Next::Done => {
                    s.current = None;
                    s.status = "done";
                }
                Next::Failed(e) => {
                    s.status = "failed";
                    s.error = Some(e);
                    break;
                }
                Next::RetryAfter { delay_ms, attempt, .. } => {
                    s.attempt = attempt - 1;
                    if delay_ms <= INLINE_MAX_WAIT_MS || mode == Mode::Inline {
                        tokio::time::sleep(Duration::from_millis(delay_ms.min(INLINE_MAX_WAIT_MS))).await;
                    } else {
                        s.status = "waiting";
                        s.waiting_for = Some("delay");
                        s.resume_at = Some(now_secs() + (delay_ms / 1000) as i64);
                        save_run(engine, s).await?;
                        return Ok(());
                    }
                }
            }
            if mode == Mode::Durable {
                save_run(engine, s).await?;
            }
        }
        if s.status == "running" {
            s.status = "done";
        }
        if mode == Mode::Durable {
            save_run(engine, s).await?;
        }
        Ok(())
    })
}

/// Tells the admins who may decide an approval step that it is waiting.
/// A failure here is logged and never fails the run.
async fn notify_approvers(engine: &Engine, s: &RunState, op: &Operation) {
    let (Operation::WaitForApproval { policy, message }, Some(run_id)) = (op, s.id) else { return };
    let message = messaging::text_of(&flow::render(message, &s.ctx));
    let n = notifications::NewNotification {
        kind: "approval",
        title: Some(s.flow.name.clone()).filter(|t| !t.is_empty()),
        message: if message.trim().is_empty() { format!("Run #{run_id} of `{}` is waiting for your approval", s.flow.id) } else { message },
        link: None,
        data: json!({ "flow": s.flow.id, "run_id": run_id, "policy": policy }),
    };
    let result = async {
        let admins = notifications::policy_holders(engine, policy).await?;
        notifications::send(engine, &admins, &n).await
    }
    .await;
    if let Err(e) = result {
        tracing::warn!(run = run_id, error = %e, "could not notify approvers");
    }
}

/// Data access for a step: same permissions as the run's principal.
fn data<'a>(engine: &'a Engine, s: &RunState) -> DataService<'a> {
    DataService { engine, principal: s.principal.clone(), ip: None, locale: None, depth: s.depth + 1 }
}

async fn run_step(engine: &Engine, s: &mut RunState, node_id: &str, op: &Operation, timeout_ms: Option<u64>, mode: Mode) -> laravel::Result<Outcome> {
    // Scripts are code: never render templates into them (injection). They
    // read the run context as `input` instead.
    if let Operation::Script { source, .. } = op {
        let out = run_script(source, &s.ctx, timeout_ms).await?;
        return Ok(Outcome::Done(StepResult::Ok(out)));
    }
    // Plugin code is never rendered: only its input is, and the plugin sees
    // that input alone.
    if let Operation::Plugin { plugin, operation, input } = op {
        let input = flow::render(input, &s.ctx);
        let out = super::plugins::run(engine, plugin, operation, &input).await?;
        return Ok(Outcome::Done(StepResult::Ok(out)));
    }
    // Every string in the operation may use {{ templates }} over the run context.
    let rendered = flow::render(&serde_json::to_value(op).map_err(|e| laravel::Error::msg(e.to_string()))?, &s.ctx);
    let op: Operation = serde_json::from_value(rendered).map_err(|e| laravel::abort_with(422, format!("step `{node_id}`: {e}")))?;
    let ok = |v: Value| Ok(Outcome::Done(StepResult::Ok(v)));
    match op {
        Operation::Condition { filter } => {
            let f = Filter::parse(&filter).map_err(crate::http::error::core)?;
            Ok(Outcome::Done(StepResult::Matched(filter::matches(&f, &s.ctx))))
        }
        Operation::Switch { value } => {
            let key = match value {
                Value::String(v) => v,
                Value::Null => String::new(),
                other => other.to_string(),
            };
            Ok(Outcome::Done(StepResult::Branch(key)))
        }
        Operation::ReadItems { collection, query } => {
            let mut q: ReadQuery = serde_json::from_value(if query.is_null() { json!({}) } else { query })
                .map_err(|e| laravel::abort_with(422, e.to_string()))?;
            q.limit = Some(q.limit.unwrap_or(100).min(500));
            let out = data(engine, s).list(&collection, &q).await?;
            ok(out["data"].clone())
        }
        Operation::CreateItem { collection, payload } => {
            let map = payload.as_object().cloned().ok_or_else(|| laravel::abort_with(422, "payload must be an object"))?;
            let out = data(engine, s).create(&collection, &map).await?;
            ok(out["data"].clone())
        }
        Operation::UpdateItems { collection, filter, payload } => {
            let map = payload.as_object().cloned().ok_or_else(|| laravel::abort_with(422, "payload must be an object"))?;
            let svc = data(engine, s);
            let ids = matching_ids(&svc, &collection, filter).await?;
            for id in &ids {
                svc.update(&collection, *id, &map).await?;
            }
            ok(json!({ "updated": ids.len(), "ids": ids }))
        }
        Operation::DeleteItems { collection, filter } => {
            let svc = data(engine, s);
            let ids = matching_ids(&svc, &collection, filter).await?;
            for id in &ids {
                svc.delete(&collection, *id).await?;
            }
            ok(json!({ "deleted": ids.len(), "ids": ids }))
        }
        Operation::Request {
            method,
            url,
            mut headers,
            body,
            sign,
        } => {
            // A branch never calls out: webhooks would act on real systems.
            if let Some(skipped) = super::branches::mute("flow request") {
                return ok(skipped);
            }
            let body = if sign {
                // The exact bytes sent are the ones signed.
                let raw = if body.is_null() {
                    Vec::new()
                } else {
                    serde_json::to_vec(&body).map_err(|e| laravel::Error::msg(e.to_string()))?
                };
                let secret = flow_secret(engine, &s.flow.id).await?;
                let now = sqlx::types::chrono::Utc::now().timestamp();
                // A header of the same name set in the step never travels with these.
                headers.retain(|k, _| {
                    !k.eq_ignore_ascii_case(flow::TIMESTAMP_HEADER) && !k.eq_ignore_ascii_case(flow::SIGNATURE_HEADER)
                });
                headers.insert(flow::TIMESTAMP_HEADER.into(), Value::String(now.to_string()));
                headers.insert(
                    flow::SIGNATURE_HEADER.into(),
                    Value::String(flow::webhook_signature(&secret, now, &raw)),
                );
                Body::Raw(raw)
            } else {
                Body::Json(body)
            };
            ok(http_request(&method, &url, &headers, body, timeout_ms).await?)
        }
        Operation::Transform { value } => ok(value),
        Operation::SetVariable { name, value } => {
            s.ctx["$vars"][name.as_str()] = value.clone();
            ok(value)
        }
        Operation::Log { message } => {
            tracing::info!(flow = %s.flow.id, step = %node_id, message = %message, "flow log");
            ok(message)
        }
        Operation::Throw { message, status } => {
            let text = message.as_str().map(str::to_owned).unwrap_or_else(|| message.to_string());
            Err(laravel::abort_with(status.clamp(400, 599), text))
        }
        Operation::SendSms { to, body } => {
            let to = to.as_str().ok_or_else(|| laravel::abort_with(422, "`to` must be a phone number"))?.to_owned();
            let phone = majan_core::auth::normalize_phone(&to, &crate::http::handlers::users::default_country().await?).map_err(crate::http::error::core)?;
            let text = body.as_str().map(str::to_owned).unwrap_or_else(|| body.to_string());
            ok(super::messaging::send_sms(&phone, &text).await?)
        }
        Operation::Delay { duration } => {
            let ms = flow::parse_duration_ms(&duration).map_err(crate::http::error::core)?;
            if ms <= 5_000 || mode == Mode::Inline {
                tokio::time::sleep(Duration::from_millis(ms.min(INLINE_MAX_WAIT_MS))).await;
                return ok(Value::Null);
            }
            let next = s.flow.nodes.get(node_id).and_then(|n| n.next.success.clone());
            Ok(Outcome::Pause { waiting_for: "delay", resume_at: Some(now_secs() + (ms / 1000) as i64), next })
        }
        Operation::WaitForApproval { .. } => Ok(Outcome::Pause { waiting_for: "approval", resume_at: None, next: None }),
        Operation::RunFlow { flow: key, payload } => ok(run_inline(engine, &key, json!({ "payload": payload }), s.principal.clone(), s.depth + 1).await?),
        Operation::ForEach { items, body_flow, concurrency } => {
            let items = items.as_array().cloned().unwrap_or_default();
            if items.len() > 1_000 {
                return Err(laravel::abort_with(422, "for_each accepts at most 1000 items"));
            }
            let (principal, depth) = (s.principal.clone(), s.depth + 1);
            let results: Vec<laravel::Result<Value>> = futures::stream::iter(items.into_iter().enumerate())
                .map(|(i, item)| {
                    let (key, principal) = (body_flow.clone(), principal.clone());
                    async move { run_inline(engine, &key, json!({ "payload": item, "index": i }), principal, depth).await }
                })
                .buffered(concurrency.max(1) as usize)
                .collect()
                .await;
            ok(Value::Array(results.into_iter().collect::<laravel::Result<Vec<_>>>()?))
        }
        Operation::Parallel { branches } => {
            let futures = branches.iter().map(|start| {
                let mut branch = RunState { id: None, current: Some(start.clone()), steps: vec![], ..s.clone() };
                async move {
                    advance(engine, &mut branch, Mode::Inline).await?;
                    if branch.status == "failed" {
                        return Err(laravel::abort_with(422, branch.error.unwrap_or_default()));
                    }
                    Ok::<_, laravel::Error>(branch)
                }
            });
            let done = futures::future::try_join_all(futures).await?;
            let mut out = Map::new();
            for (start, branch) in branches.iter().zip(done) {
                // Branch step outputs become visible to the steps after the join.
                if let (Some(src), Some(dst)) = (branch.ctx.as_object(), s.ctx.as_object_mut()) {
                    for (k, v) in src.iter().filter(|(k, _)| !k.starts_with('$')) {
                        dst.insert(k.clone(), v.clone());
                    }
                }
                out.insert(start.clone(), branch.output());
                s.steps.extend(branch.steps);
            }
            ok(Value::Object(out))
        }
        Operation::SendEmail { to, subject, body } => ok(messaging::send_email(&to, &subject, &body).await?),
        Operation::SendWhatsapp { to, template, params } => {
            let to = messaging::text_of(&to);
            let phone = majan_core::auth::normalize_phone(&to, &crate::http::handlers::users::default_country().await?).map_err(crate::http::error::core)?;
            let secs = (timeout_ms.unwrap_or(15_000).clamp(1_000, 60_000) / 1_000) as i64;
            ok(messaging::send_whatsapp(&phone, &template, &params, secs).await?)
        }
        Operation::Notify { admins, message, title, link } => {
            let n = notifications::NewNotification {
                kind: "message",
                title: Some(messaging::text_of(&title)).filter(|t| !t.is_empty()),
                message: messaging::text_of(&message),
                link: notifications::safe_link(link)?,
                data: json!({ "flow": s.flow.id, "run_id": s.id }),
            };
            if n.message.trim().is_empty() {
                return Err(laravel::abort_with(422, "`message` is required"));
            }
            let recipients = notifications::resolve_recipients(engine, &admins).await?;
            let sent = notifications::send(engine, &recipients, &n).await?;
            ok(json!({ "notified": sent }))
        }
        Operation::Ai { prompt, json, schema, system, model } => {
            // Model calls are slow; the step timeout may extend up to 10 minutes.
            let secs = (timeout_ms.unwrap_or(180_000).clamp(5_000, 600_000) / 1_000) as i64;
            let req = messaging::AiRequest {
                prompt: messaging::text_of(&prompt),
                system: system.as_ref().map(messaging::text_of),
                json,
                schema: schema.as_ref(),
                model,
                timeout_secs: secs,
            };
            ok(messaging::ask_claude(req).await?)
        }
        Operation::Script { .. } | Operation::Plugin { .. } => unreachable!("scripts and plugins run before rendering"),
    }
}

pub(crate) async fn run_script(source: &str, ctx: &Value, timeout_ms: Option<u64>) -> laravel::Result<Value> {
    let limits = script::Limits { timeout: std::time::Duration::from_millis(majan_core::script::timeout_ms(timeout_ms)), ..Default::default() };
    let (source, input) = (source.to_owned(), ctx.clone());
    let result = tokio::task::spawn_blocking(move || script::run(&source, &input, limits))
        .await
        .map_err(|e| laravel::Error::msg(e.to_string()))?;
    match result {
        Ok(v) => Ok(v),
        // The script's own fault: a step failure the flow can branch on.
        Err(e @ script::ScriptError::Failed(_)) => Err(laravel::abort_with(422, e.to_string())),
        Err(e @ script::ScriptError::Host(_)) => Err(laravel::Error::msg(e.to_string())),
    }
}

async fn matching_ids(svc: &DataService<'_>, collection: &str, filter: Value) -> laravel::Result<Vec<i64>> {
    let q = ReadQuery { fields: Some(vec!["id".into()]), filter: Some(filter), limit: Some(500), ..Default::default() };
    let out = svc.list(collection, &q).await?;
    Ok(out["data"].as_array().map(|a| a.iter().filter_map(|r| r["id"].as_i64()).collect()).unwrap_or_default())
}

/// Outgoing HTTP with SSRF protection: private, loopback and link-local
/// addresses are refused unless MAJAN_FLOW_ALLOW_PRIVATE_NETWORK=true.
/// What a `request` step sends.
enum Body {
    Json(Value),
    /// Bytes already serialized (and signed), sent as JSON as they are.
    Raw(Vec<u8>),
}

/// The flow's own secret, which signs its requests.
async fn flow_secret(engine: &Engine, key: &str) -> laravel::Result<String> {
    let secret: Option<Option<String>> = sqlx::query_scalar("SELECT secret FROM majan_flows WHERE key = $1")
        .bind(key)
        .fetch_optional(engine.pool())
        .await
        .map_err(db)?;
    secret
        .flatten()
        .filter(|s| !s.is_empty())
        .ok_or_else(|| laravel::abort_with(422, "this flow has no secret to sign with"))
}

async fn http_request(
    method: &str,
    url: &str,
    headers: &Map<String, Value>,
    body: Body,
    timeout_ms: Option<u64>,
) -> laravel::Result<Value> {
    let parsed = url::Url::parse(url).map_err(|_| laravel::abort_with(422, "invalid URL"))?;
    if !matches!(parsed.scheme(), "http" | "https") {
        return Err(laravel::abort_with(422, "only http and https URLs are allowed"));
    }
    let host = parsed.host_str().ok_or_else(|| laravel::abort_with(422, "URL has no host"))?;
    let allow_private = std::env::var("MAJAN_FLOW_ALLOW_PRIVATE_NETWORK").map(|v| v == "true").unwrap_or(false);
    // The addresses checked here are the only ones used (no second lookup,
    // so no DNS rebinding), and redirects are not followed (a public host
    // could otherwise send the request on to a private one).
    let mut pinned: Option<(String, Vec<std::net::SocketAddr>)> = None;
    if !allow_private {
        let port = parsed.port_or_known_default().unwrap_or(443);
        let addrs: Vec<std::net::SocketAddr> = tokio::net::lookup_host((host, port))
            .await
            .map_err(|e| laravel::abort_with(422, format!("cannot resolve host: {e}")))?
            .collect();
        if addrs.is_empty() || addrs.iter().any(|a| is_private(a.ip())) {
            return Err(laravel::abort_with(422, "requests to private networks are blocked"));
        }
        pinned = Some((host.trim_start_matches('[').trim_end_matches(']').to_owned(), addrs));
    }
    let timeout_secs = (timeout_ms.unwrap_or(15_000).clamp(1_000, 60_000) / 1_000) as i64;
    let mut req = match method.to_uppercase().as_str() {
        "GET" => client::get(url),
        "POST" => client::post(url),
        "PUT" => client::put(url),
        "PATCH" => client::patch(url),
        "DELETE" => client::delete(url),
        other => return Err(laravel::abort_with(422, format!("unsupported method `{other}`"))),
    }
    .timeout(timeout_secs.seconds());
    // Never through a proxy from the environment: it would reach whatever
    // address it resolves, past the check above.
    req = req.configure_transport(move |t| {
        let t = t.no_proxy();
        match &pinned {
            Some((host, addrs)) => t.redirect(client::reqwest::redirect::Policy::none()).resolve_to_addrs(host, addrs),
            None => t,
        }
    });
    for (k, v) in headers {
        if let Some(v) = v.as_str() {
            req = req.header(k.as_str(), v);
        }
    }
    match body {
        Body::Json(v) if !v.is_null() => req = req.json(v),
        Body::Raw(raw) if !raw.is_empty() => req = req.body(raw, "application/json"),
        _ => {}
    }
    let res = req.await?;
    let status = res.status().as_u16();
    let text = res.text();
    let data = serde_json::from_str::<Value>(&text).unwrap_or_else(|_| Value::String(text.chars().take(65_536).collect()));
    if !(200..300).contains(&status) {
        return Err(laravel::abort_with(422, format!("HTTP {status}")));
    }
    Ok(json!({ "status": status, "data": data }))
}

pub(crate) fn is_private(ip: IpAddr) -> bool {
    use std::net::Ipv4Addr;
    if let IpAddr::V6(v6) = ip {
        let s = v6.segments();
        let o = v6.octets();
        // IPv4-mapped (::ffff:a.b.c.d) and NAT64 (64:ff9b::/96) addresses reach IPv4 hosts.
        if let Some(v4) = v6.to_ipv4_mapped() {
            return is_private(IpAddr::V4(v4));
        }
        if s[0] == 0x64 && s[1] == 0xff9b && s[2..6] == [0, 0, 0, 0] {
            return is_private(IpAddr::V4(Ipv4Addr::new(o[12], o[13], o[14], o[15])));
        }
        // 6to4 (2002::/16) carries an IPv4 address in its next 32 bits.
        if s[0] == 0x2002 {
            return is_private(IpAddr::V4(Ipv4Addr::new(o[2], o[3], o[4], o[5])));
        }
        // Teredo (2001::/32), local-use NAT64 (64:ff9b:1::/48) and multicast (ff00::/8).
        if (s[0] == 0x2001 && s[1] == 0) || (s[0] == 0x64 && s[1] == 0xff9b && s[2] == 1) || o[0] == 0xff {
            return true;
        }
    }
    match ip {
        IpAddr::V4(v4) => {
            let o = v4.octets();
            v4.is_private()
                || v4.is_loopback()
                || v4.is_link_local()
                || v4.is_unspecified()
                || v4.is_broadcast()
                || v4.is_multicast()
                // 0.0.0.0/8 ("this network"), 100.64.0.0/10 (CGNAT), 198.18.0.0/15 (benchmarking), 240.0.0.0/4 (reserved).
                || o[0] == 0
                || (o[0] == 100 && (o[1] & 0xc0) == 64)
                || (o[0] == 198 && (o[1] & 0xfe) == 18)
                || o[0] >= 240
        }
        IpAddr::V6(v6) => {
            v6.is_loopback()
                || v6.is_unspecified()
                || (v6.segments()[0] & 0xfe00) == 0xfc00
                || (v6.segments()[0] & 0xffc0) == 0xfe80
        }
    }
}

// ---- entry points ------------------------------------------------------------

/// Runs a flow to completion inside the current request and returns its output.
pub fn run_inline<'a>(engine: &'a Engine, key: &'a str, trigger: Value, principal: Principal, depth: u8) -> BoxFut<'a, laravel::Result<Value>> {
    Box::pin(async move {
        if depth > MAX_DEPTH {
            return Err(laravel::abort_with(422, "flows are nested too deeply"));
        }
        let rec = load(engine, key).await?.ok_or_else(|| laravel::abort_with(404, format!("unknown flow `{key}`")))?;
        let principal = effective_principal(&rec.flow, principal);
        let mut s = RunState::new(rec.flow, trigger, principal, depth);
        tracked(engine, &mut s, Mode::Inline).await?;
        if s.status == "failed" {
            return Err(laravel::abort_with(422, s.error.unwrap_or_else(|| "flow failed".into())));
        }
        Ok(s.output())
    })
}

/// A flow configured to run with its own policy uses a service account.
fn effective_principal(flow: &Flow, triggered_by: Principal) -> Principal {
    match (flow.run_as, &flow.policy) {
        (flow::RunAs::FlowPolicy, Some(p)) => Principal::Service { policy: p.clone() },
        _ => triggered_by,
    }
}

/// Starts a durable run in the background; returns its id immediately.
pub async fn start(engine: &Engine, flow: Flow, trigger: Value, principal: Principal, depth: u8) -> laravel::Result<i64> {
    let principal = effective_principal(&flow, principal);
    let mut s = RunState::new(flow, trigger, principal, depth);
    let id = insert_run(engine, &s).await?;
    s.id = Some(id);
    let engine = engine.clone();
    let scope = serde_json::from_value::<Option<super::tenancy::Scope>>(s.ctx["$tenant"].clone()).ok().flatten();
    task::background(async move {
        if let Err(e) = super::tenancy::with_scope(scope, tracked(&engine, &mut s, Mode::Durable)).await {
            tracing::error!(error = %e, run = id, "flow run crashed");
        }
        Ok(())
    })?;
    Ok(id)
}

/// Continues a stored run (after a delay, an approval, a retry or a crash).
pub async fn resume(engine: &Engine, id: i64, approval: Option<bool>) -> laravel::Result<()> {
    let Some(mut s) = load_run(engine, id).await? else { return Err(laravel::abort_with(404, "unknown run")) };
    if let (Some(approved), Some(node)) = (approval, s.current.clone()) {
        s.steps.push(StepLog { node: node.clone(), status: if approved { "approved" } else { "rejected" }.into(), output: Value::Bool(approved), error: None, attempt: 1, ms: 0, at: now_secs() });
        match flow::next_step(&s.flow, &node, &StepResult::Matched(approved)) {
            Next::Run(n) => s.current = Some(n),
            _ => s.current = None,
        }
    }
    let engine = engine.clone();
    let scope = serde_json::from_value::<Option<super::tenancy::Scope>>(s.ctx["$tenant"].clone()).ok().flatten();
    task::background(async move {
        if let Err(e) = super::tenancy::with_scope(scope, tracked(&engine, &mut s, Mode::Durable)).await {
            tracing::error!(error = %e, run = id, "flow run crashed");
        }
        Ok(())
    })?;
    Ok(())
}

/// Atomically claims a waiting run so two workers never resume it twice.
pub async fn claim(engine: &Engine, id: i64, waiting_for: &str) -> laravel::Result<bool> {
    let n = sqlx::query(
        "UPDATE majan_flow_runs SET status = 'running', waiting_for = NULL, resume_at = NULL, updated_at = now()
         WHERE id = $1 AND status = 'waiting' AND waiting_for = $2",
    )
    .bind(id)
    .bind(waiting_for)
    .execute(engine.pool())
    .await
    .map_err(db)?
    .rows_affected();
    Ok(n == 1)
}

fn event_name(action: Action) -> &'static str {
    match action {
        Action::Create => "create",
        Action::Read => "read",
        Action::Update => "update",
        Action::Delete => "delete",
    }
}

fn listens(flow: &Flow, collection: &str, action: Action, blocking: bool) -> bool {
    flow.active
        && matches!(&flow.trigger, Trigger::Event { collections, actions, blocking: b }
            if *b == blocking && actions.contains(&action) && collections.iter().any(|c| c == collection || c == "*"))
}

/// Blocking event flows run before a write. They may validate (throw), or
/// replace the payload by setting the `payload` variable.
pub async fn before_write(
    engine: &Engine,
    principal: &Principal,
    collection: &str,
    action: Action,
    key: Option<i64>,
    payload: Map<String, Value>,
    depth: u8,
) -> laravel::Result<Map<String, Value>> {
    if depth >= MAX_DEPTH || majan_core::schema::is_system_collection(collection) {
        return Ok(payload);
    }
    let listening: Vec<_> = load_all(engine)
        .await?
        .into_iter()
        .filter(|r| listens(&r.flow, collection, action, true))
        .collect();
    if listening.is_empty() {
        return Ok(payload);
    }
    // Encrypted values never reach flows (or their stored runs).
    let mut payload = payload;
    let sealed = match sealed_collection(engine, collection).await? {
        Some(c) => majan_core::sealed::take(&c, &mut payload),
        None => Map::new(),
    };
    for rec in listening {
        let trigger = json!({ "event": event_name(action), "collection": collection, "key": key, "payload": payload, "tenant": super::tenancy::current_tenant() });
        let principal = effective_principal(&rec.flow, principal.clone());
        let mut s = RunState::new(rec.flow, trigger, principal, depth + 1);
        tracked(engine, &mut s, Mode::Inline).await?;
        if s.status == "failed" {
            return Err(laravel::abort_with(422, s.error.unwrap_or_else(|| "rejected by a flow".into())));
        }
        if let Some(Value::Object(p)) = s.ctx["$vars"].get("payload") {
            payload = p.clone();
        }
    }
    payload.extend(sealed);
    Ok(payload)
}

/// The collection, when it has encrypted fields.
async fn sealed_collection(engine: &Engine, name: &str) -> laravel::Result<Option<majan_core::schema::Collection>> {
    use majan_core::ports::SchemaRepository;
    let found = engine.find(name).await.map_err(crate::http::error::port)?;
    Ok(found.filter(|c| majan_core::sealed::fields(c).next().is_some()))
}

/// Non-blocking event flows start after a successful write.
pub async fn after_write(engine: &Engine, principal: &Principal, collection: &str, action: Action, key: i64, payload: Value, depth: u8) {
    if depth >= MAX_DEPTH || majan_core::schema::is_system_collection(collection) {
        return;
    }
    let flows = match load_all(engine).await {
        Ok(f) => f,
        Err(e) => return tracing::error!(error = %e, "could not load flows"),
    };
    let listening: Vec<_> = flows
        .into_iter()
        .filter(|r| listens(&r.flow, collection, action, false))
        .collect();
    if listening.is_empty() {
        return;
    }
    let mut payload = payload;
    if let Value::Object(p) = &mut payload {
        match sealed_collection(engine, collection).await {
            Ok(Some(c)) => majan_core::sealed::mask(&c, p),
            Ok(None) => {}
            Err(e) => return tracing::error!(error = %e, "could not load the collection for event flows"),
        }
    }
    for rec in listening {
        let trigger = json!({ "event": event_name(action), "collection": collection, "key": key, "payload": payload, "tenant": super::tenancy::current_tenant() });
        if let Err(e) = start(engine, rec.flow, trigger, principal.clone(), depth + 1).await {
            tracing::error!(error = %e, "could not start event flow");
        }
    }
}

/// Called every minute by the scheduler: starts due schedules, resumes due
/// delays, and recovers runs left "running" by a crashed process.
pub async fn tick(engine: &Engine) -> laravel::Result<()> {
    let minute = now_secs() / 60 * 60;
    for rec in load_all(engine).await? {
        let Trigger::Schedule { cron, .. } = &rec.flow.trigger else { continue };
        if !rec.flow.active || !flow::Cron::parse(cron).is_ok_and(|c| c.is_due(minute)) {
            continue;
        }
        // One run per flow per minute, even with several schedulers.
        let fresh: bool = sqlx::query_scalar(
            "SELECT NOT EXISTS (SELECT 1 FROM majan_flow_runs WHERE flow_key = $1 AND created_at >= to_timestamp($2::bigint)
               AND context->'$trigger'->>'type' = 'schedule')",
        )
        .bind(&rec.flow.id)
        .bind(minute)
        .fetch_one(engine.pool())
        .await
        .map_err(db)?;
        if fresh {
            // Scheduled flows are platform work; they choose tenants in their steps.
            let scope = super::tenancy::shared().then_some(super::tenancy::Scope::Platform);
            super::tenancy::with_scope(scope, start(engine, rec.flow, json!({ "type": "schedule", "at": minute }), Principal::Public, 0)).await?;
        }
    }
    let due: Vec<i64> = sqlx::query_scalar("SELECT id FROM majan_flow_runs WHERE status = 'waiting' AND waiting_for = 'delay' AND resume_at <= now() LIMIT 200")
        .fetch_all(engine.pool())
        .await
        .map_err(db)?;
    for id in due {
        if claim(engine, id, "delay").await? {
            resume(engine, id, None).await?;
        }
    }
    let stale: Vec<i64> = sqlx::query_scalar(
        "UPDATE majan_flow_runs SET updated_at = now() WHERE id IN (
           SELECT id FROM majan_flow_runs WHERE status = 'running' AND updated_at < now() - interval '5 minutes' LIMIT 50
         ) RETURNING id",
    )
    .fetch_all(engine.pool())
    .await
    .map_err(db)?;
    for id in stale {
        resume(engine, id, None).await?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::is_private;

    #[test]
    fn private_addresses_include_mapped_and_nat64_forms() {
        for ip in ["127.0.0.1", "10.1.2.3", "169.254.169.254", "::1", "::ffff:169.254.169.254", "::ffff:127.0.0.1", "64:ff9b::a9fe:a9fe", "fd00::1", "fe80::1"] {
            assert!(is_private(ip.parse().unwrap()), "{ip}");
        }
        for ip in ["1.1.1.1", "2606:4700::1111", "::ffff:1.1.1.1"] {
            assert!(!is_private(ip.parse().unwrap()), "{ip}");
        }
    }

    #[test]
    fn private_addresses_include_reserved_and_tunnelled_ranges() {
        for ip in [
            "0.1.2.3", "198.18.0.1", "198.19.255.255", "240.0.0.1", "255.255.255.254", "224.0.0.1", "100.64.0.1",
            "2002:7f00:1::", "2002:a9fe:a9fe::1", "2002:0a00:0001::", "2001:0:4136:e378::1", "ff02::1", "ff05::2",
            "64:ff9b:1::a00:1", "64:ff9b:1:ffff::1",
        ] {
            assert!(is_private(ip.parse().unwrap()), "{ip}");
        }
        for ip in ["198.17.255.255", "198.20.0.1", "223.255.255.255", "2002:0101:0101::1", "2001:db8::1", "2001:4860::8888"] {
            assert!(!is_private(ip.parse().unwrap()), "{ip}");
        }
    }
}
