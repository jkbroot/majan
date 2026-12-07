//! Flows: event-driven, durable automation.
//!
//! A flow is a trigger plus a graph of operations. Compared with a simple
//! "chain of steps", Majan flows add:
//! - **blocking triggers** (`before` events) that can validate, modify or reject a write;
//! - **branches**: `condition`, multi-way `switch`, `parallel` + join, `for_each` with a concurrency cap;
//! - **durability**: each step is a checkpoint (Laravel for Rust durable workflows),
//!   so `delay` / `wait_for_approval` can last days and survive restarts;
//! - **per-step reliability**: retries with exponential backoff, timeout, failure branch;
//! - **versioning**: a run is pinned to the flow version it started with;
//! - **replay**: resume a failed run from the failed step, with full step history;
//! - **least privilege**: a flow runs as the triggering user or as its own policy.
//!
//! This module holds the definition, validation, the template language and a
//! pure state machine that decides the next step. The server executes steps.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::error::{CoreError, CoreResult};
use crate::permission::Action;

pub const MAX_NODES: usize = 200;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Trigger {
    /// Data events. `blocking: true` runs inside the request before the write
    /// and may change the payload or reject it.
    Event {
        collections: Vec<String>,
        actions: Vec<Action>,
        #[serde(default)]
        blocking: bool,
    },
    /// Cron expression, evaluated in `timezone`.
    Schedule {
        cron: String,
        #[serde(default = "utc")]
        timezone: String,
    },
    /// Incoming webhook at `/flows/hooks/{id}`, optionally HMAC-signed.
    Webhook {
        #[serde(default)]
        require_signature: bool,
    },
    /// A button in the panel, with an optional input form.
    Manual {
        collections: Vec<String>,
        #[serde(default)]
        confirm: bool,
    },
    /// Called by a custom API endpoint (see [`crate::endpoint`]).
    Endpoint,
    /// Called from another flow (`run_flow`).
    Flow,
}

fn utc() -> String {
    "UTC".into()
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum Operation {
    Condition {
        filter: Value,
    },
    /// Picks the branch whose key equals the resolved `value`, else `default`.
    Switch {
        value: Value,
    },
    ReadItems {
        collection: String,
        #[serde(default)]
        query: Value,
    },
    CreateItem {
        collection: String,
        payload: Value,
    },
    UpdateItems {
        collection: String,
        filter: Value,
        payload: Value,
    },
    DeleteItems {
        collection: String,
        filter: Value,
    },
    Request {
        method: String,
        url: String,
        #[serde(default)]
        headers: Map<String, Value>,
        #[serde(default)]
        body: Value,
        /// Signs the request with the flow's secret ([`webhook_signature`]),
        /// so the receiver can tell it came from this flow.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        sign: bool,
    },
    /// Builds a new JSON value from templates.
    Transform {
        value: Value,
    },
    SetVariable {
        name: String,
        value: Value,
    },
    /// JavaScript run in a WebAssembly sandbox with CPU, memory and time
    /// limits and no network, files, environment or real clock. The run
    /// context is its `input`; what it returns is the step's result.
    Script {
        language: String,
        source: String,
    },
    /// An operation of an installed plugin (see [`crate::plugin`]). Only
    /// `input` is template-rendered; the plugin code sees nothing else.
    Plugin {
        plugin: String,
        operation: String,
        #[serde(default)]
        input: Value,
    },
    SendEmail {
        to: Value,
        subject: Value,
        body: Value,
    },
    SendSms {
        to: Value,
        body: Value,
    },
    SendWhatsapp {
        to: Value,
        template: String,
        #[serde(default)]
        params: Value,
    },
    /// In-panel notification. `admins`: an admin id, an email, `"super"`,
    /// `{"policy": "<key>"}`, or an array of these.
    Notify {
        admins: Value,
        message: Value,
        #[serde(default)]
        title: Value,
        /// Panel path opened from the notification (must start with `/`).
        #[serde(default)]
        link: Option<String>,
    },
    /// Durable sleep (`"10m"`, `"3d"`).
    Delay {
        duration: String,
    },
    /// Pauses until an admin approves/rejects in the panel (human-in-the-loop).
    WaitForApproval {
        policy: String,
        #[serde(default)]
        message: Value,
    },
    /// Runs `body` (another flow) for each item of `items`.
    ForEach {
        items: Value,
        body_flow: String,
        #[serde(default = "one")]
        concurrency: u8,
    },
    /// Starts all `branches` (node ids) and waits for them before `next`.
    Parallel {
        branches: Vec<String>,
    },
    RunFlow {
        flow: String,
        #[serde(default)]
        payload: Value,
    },
    /// Calls Claude with a prompt template. With `schema` (a JSON Schema) the
    /// output is guaranteed to match it; with `json: true` alone the reply is
    /// parsed as JSON; otherwise it is text.
    Ai {
        prompt: Value,
        #[serde(default)]
        json: bool,
        #[serde(default)]
        schema: Option<Value>,
        #[serde(default)]
        system: Option<Value>,
        /// Overrides MAJAN_AI_MODEL for this step.
        #[serde(default)]
        model: Option<String>,
    },
    Log {
        message: Value,
    },
    /// Ends the run as failed; in a blocking flow the write is rejected with `message`.
    Throw {
        message: Value,
        #[serde(default = "status_400")]
        status: u16,
    },
}

fn one() -> u8 {
    1
}
fn status_400() -> u16 {
    400
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Retry {
    pub attempts: u8,
    /// First backoff in ms; doubles each attempt, capped at 1h.
    pub backoff_ms: u64,
}

impl Default for Retry {
    fn default() -> Self {
        Self {
            attempts: 1,
            backoff_ms: 1000,
        }
    }
}

impl Retry {
    pub fn delay_for(&self, attempt: u8) -> u64 {
        self.backoff_ms
            .saturating_mul(1u64 << attempt.min(20))
            .min(3_600_000)
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Edges {
    #[serde(default)]
    pub success: Option<String>,
    #[serde(default)]
    pub failure: Option<String>,
    /// For `switch`: value → node.
    #[serde(default)]
    pub branches: BTreeMap<String, String>,
    #[serde(default)]
    pub default: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Node {
    #[serde(flatten)]
    pub operation: Operation,
    #[serde(default)]
    pub next: Edges,
    #[serde(default)]
    pub retry: Retry,
    #[serde(default)]
    pub timeout_ms: Option<u64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum RunAs {
    /// The user who triggered the flow (their policies apply).
    #[default]
    Trigger,
    /// The flow's own policy (a service account).
    FlowPolicy,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Flow {
    /// Taken from the URL when saving.
    #[serde(default)]
    pub id: String,
    pub name: String,
    #[serde(default = "yes")]
    pub active: bool,
    /// Assigned by the server on every save.
    #[serde(default)]
    pub version: u32,
    pub trigger: Trigger,
    pub start: String,
    pub nodes: BTreeMap<String, Node>,
    #[serde(default)]
    pub run_as: RunAs,
    #[serde(default)]
    pub policy: Option<String>,
    /// Max concurrent runs of this flow (0 = unlimited).
    #[serde(default)]
    pub concurrency: u16,
    /// Editor-only data (node positions); ignored by the runtime.
    #[serde(default, skip_serializing_if = "Value::is_null")]
    pub ui: Value,
}

fn yes() -> bool {
    true
}

/// Header names of a signed request.
pub const SIGNATURE_HEADER: &str = "X-Majan-Signature";
pub const TIMESTAMP_HEADER: &str = "X-Majan-Timestamp";

/// `sha256=` and the hex HMAC-SHA256 of `"{timestamp}.{body}"` with the
/// flow's secret. The timestamp is in the signed text so a receiver can
/// refuse old requests replayed later.
pub fn webhook_signature(secret: &str, timestamp: i64, body: &[u8]) -> String {
    use hmac::{Hmac, Mac};
    let mut mac = Hmac::<sha2::Sha256>::new_from_slice(secret.as_bytes())
        .expect("HMAC takes keys of any length");
    mac.update(timestamp.to_string().as_bytes());
    mac.update(b".");
    mac.update(body);
    let hex: String = mac
        .finalize()
        .into_bytes()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    format!("sha256={hex}")
}

impl Flow {
    /// Structural validation run before saving a flow.
    pub fn validate(&self) -> CoreResult<()> {
        let bad = |m: String| Err(CoreError::InvalidConfig(m));
        if self.nodes.is_empty() || self.nodes.len() > MAX_NODES {
            return bad(format!("a flow needs 1..={MAX_NODES} operations"));
        }
        if !self.nodes.contains_key(&self.start) {
            return bad(format!("start node `{}` does not exist", self.start));
        }
        if self.run_as == RunAs::FlowPolicy && self.policy.is_none() {
            return bad("run_as=flow_policy needs a policy".into());
        }
        for (id, node) in &self.nodes {
            for target in node.targets() {
                if !self.nodes.contains_key(target) {
                    return bad(format!("`{id}` points to unknown node `{target}`"));
                }
            }
            if let Operation::Switch { .. } = node.operation {
                if node.next.branches.is_empty() {
                    return bad(format!("switch `{id}` has no branches"));
                }
            }
            if let Operation::ForEach { concurrency, .. } = node.operation {
                if concurrency == 0 || concurrency > 50 {
                    return bad(format!("for_each `{id}` concurrency must be 1..=50"));
                }
            }
            if matches!(self.trigger, Trigger::Event { blocking: true, .. })
                && matches!(
                    node.operation,
                    Operation::Delay { .. } | Operation::WaitForApproval { .. }
                )
            {
                return bad(format!("blocking flows cannot pause (`{id}`)"));
            }
        }
        if let Trigger::Schedule { cron, timezone } = &self.trigger {
            Cron::parse(cron)?;
            if timezone != "UTC" {
                return bad("schedules run in UTC for now".into());
            }
        }
        for (id, node) in &self.nodes {
            if let Operation::Script { language, source } = &node.operation {
                if let Err(CoreError::InvalidConfig(e)) = crate::script::validate(language, source)
                {
                    return bad(format!("script `{id}`: {e}"));
                }
            }
            if let Operation::Delay { duration } = &node.operation {
                parse_duration_ms(duration)?;
            }
            // An incoming webhook checks its callers with the same secret, so
            // whoever verifies these requests could call the flow.
            if matches!(node.operation, Operation::Request { sign: true, .. })
                && matches!(self.trigger, Trigger::Webhook { .. })
            {
                return bad(format!(
                    "`{id}`: a flow started by a webhook cannot sign requests with its secret"
                ));
            }
            if let Operation::Plugin {
                plugin, operation, ..
            } = &node.operation
            {
                crate::plugin::check_reference(plugin, operation)
                    .map_err(|e| CoreError::InvalidConfig(format!("plugin step `{id}`: {e}")))?;
            }
        }
        self.assert_acyclic()?;
        let reachable = self.reachable();
        if let Some(orphan) = self.nodes.keys().find(|k| !reachable.contains(*k)) {
            return bad(format!("node `{orphan}` is unreachable"));
        }
        Ok(())
    }

    fn assert_acyclic(&self) -> CoreResult<()> {
        // Iterative DFS with colors: 0 = new, 1 = on stack, 2 = done.
        let mut color: BTreeMap<&str, u8> = BTreeMap::new();
        for root in self.nodes.keys() {
            if color.get(root.as_str()).copied().unwrap_or(0) != 0 {
                continue;
            }
            let mut stack: Vec<(&str, usize)> = vec![(root, 0)];
            color.insert(root, 1);
            while let Some((id, idx)) = stack.pop() {
                let targets: Vec<&str> = self.nodes[id].targets().collect();
                if idx < targets.len() {
                    stack.push((id, idx + 1));
                    let t = targets[idx];
                    match color.get(t).copied().unwrap_or(0) {
                        1 => {
                            return Err(CoreError::InvalidConfig(format!(
                                "cycle through `{t}`; use for_each for loops"
                            )));
                        }
                        0 => {
                            color.insert(t, 1);
                            stack.push((t, 0));
                        }
                        _ => {}
                    }
                } else {
                    color.insert(id, 2);
                }
            }
        }
        Ok(())
    }

    fn reachable(&self) -> BTreeSet<&String> {
        let mut seen = BTreeSet::new();
        let mut todo = vec![&self.start];
        while let Some(id) = todo.pop() {
            if seen.insert(id) {
                if let Some(n) = self.nodes.get(id) {
                    for t in n.targets() {
                        if let Some((k, _)) = self.nodes.get_key_value(t) {
                            todo.push(k);
                        }
                    }
                }
            }
        }
        seen
    }
}

impl Node {
    pub fn targets(&self) -> impl Iterator<Item = &str> {
        let parallel: Vec<&str> = match &self.operation {
            Operation::Parallel { branches } => branches.iter().map(String::as_str).collect(),
            _ => vec![],
        };
        self.next
            .success
            .iter()
            .chain(self.next.failure.iter())
            .chain(self.next.branches.values())
            .chain(self.next.default.iter())
            .map(String::as_str)
            .chain(parallel)
    }
}

/// What happened when the executor ran a step.
#[derive(Debug, Clone, PartialEq)]
pub enum StepResult {
    Ok(Value),
    /// For `condition`: whether it matched.
    Matched(bool),
    /// For `switch`: the resolved key.
    Branch(String),
    Failed {
        error: String,
        attempt: u8,
    },
}

#[derive(Debug, Clone, PartialEq)]
pub enum Next {
    Run(String),
    RetryAfter {
        node: String,
        delay_ms: u64,
        attempt: u8,
    },
    Done,
    Failed(String),
}

/// Pure transition function: given the step that just ran and its result,
/// what runs next. Deterministic, which is what durable replay requires.
pub fn next_step(flow: &Flow, node_id: &str, result: &StepResult) -> Next {
    let Some(node) = flow.nodes.get(node_id) else {
        return Next::Failed(format!("unknown node `{node_id}`"));
    };
    let go = |t: &Option<String>| t.clone().map_or(Next::Done, Next::Run);
    match result {
        StepResult::Ok(_) => go(&node.next.success),
        StepResult::Matched(true) => go(&node.next.success),
        StepResult::Matched(false) => node.next.failure.clone().map_or(Next::Done, Next::Run),
        StepResult::Branch(key) => match node.next.branches.get(key).or(node.next.default.as_ref())
        {
            Some(t) => Next::Run(t.clone()),
            None => Next::Done,
        },
        StepResult::Failed { error, attempt } => {
            if *attempt < node.retry.attempts {
                Next::RetryAfter {
                    node: node_id.to_owned(),
                    delay_ms: node.retry.delay_for(*attempt),
                    attempt: attempt + 1,
                }
            } else if let Some(f) = &node.next.failure {
                Next::Run(f.clone())
            } else {
                Next::Failed(error.clone())
            }
        }
    }
}

/// Resolves `{{ path }}` templates against the run context.
///
/// Context keys: `$trigger`, `$accountability`, `$vars`, `$last`, and each
/// step id. A string that is exactly one template keeps the value's JSON type
/// (`"{{ $trigger.body.qty }}"` → `3`); otherwise values are interpolated as text.
/// Templates can only read the context: there is no code execution.
pub fn render(template: &Value, ctx: &Value) -> Value {
    match template {
        Value::String(s) => render_str(s, ctx),
        Value::Array(a) => Value::Array(a.iter().map(|v| render(v, ctx)).collect()),
        Value::Object(o) => {
            Value::Object(o.iter().map(|(k, v)| (k.clone(), render(v, ctx))).collect())
        }
        other => other.clone(),
    }
}

fn render_str(s: &str, ctx: &Value) -> Value {
    let trimmed = s.trim();
    if trimmed.starts_with("{{") && trimmed.ends_with("}}") && trimmed.matches("{{").count() == 1 {
        return lookup(ctx, trimmed[2..trimmed.len() - 2].trim())
            .cloned()
            .unwrap_or(Value::Null);
    }
    let mut out = String::new();
    let mut rest = s;
    while let Some(start) = rest.find("{{") {
        out.push_str(&rest[..start]);
        let Some(end) = rest[start..].find("}}") else {
            out.push_str(&rest[start..]);
            return Value::String(out);
        };
        let path = rest[start + 2..start + end].trim();
        match lookup(ctx, path) {
            Some(Value::String(v)) => out.push_str(v),
            Some(Value::Null) | None => {}
            Some(v) => out.push_str(&v.to_string()),
        }
        rest = &rest[start + end + 2..];
    }
    out.push_str(rest);
    Value::String(out)
}

fn lookup<'a>(ctx: &'a Value, path: &str) -> Option<&'a Value> {
    path.split('.').try_fold(ctx, |cur, key| match cur {
        Value::Object(o) => o.get(key),
        Value::Array(a) => key.parse::<usize>().ok().and_then(|i| a.get(i)),
        _ => None,
    })
}

/// Parses "30s", "10m", "2h", "3d" into milliseconds (max 90 days).
pub fn parse_duration_ms(s: &str) -> CoreResult<u64> {
    let s = s.trim();
    let bad = || CoreError::InvalidConfig(format!("invalid duration `{s}` (use 30s, 10m, 2h, 3d)"));
    let (num, unit) = s.split_at(s.find(|c: char| !c.is_ascii_digit()).ok_or_else(bad)?);
    let n: u64 = num.parse().map_err(|_| bad())?;
    let ms = match unit {
        "s" => n * 1_000,
        "m" => n * 60_000,
        "h" => n * 3_600_000,
        "d" => n * 86_400_000,
        _ => return Err(bad()),
    };
    if ms == 0 || ms > 90 * 86_400_000 {
        return Err(bad());
    }
    Ok(ms)
}

/// A five-field cron expression (`min hour day-of-month month day-of-week`),
/// supporting `*`, lists `1,5`, ranges `1-5` and steps `*/15`. Evaluated in UTC.
#[derive(Debug, Clone, PartialEq)]
pub struct Cron {
    fields: [Vec<bool>; 5],
}

const CRON_RANGES: [(u32, u32); 5] = [(0, 59), (0, 23), (1, 31), (1, 12), (0, 6)];

impl Cron {
    pub fn parse(expr: &str) -> CoreResult<Self> {
        let bad = |m: &str| CoreError::InvalidConfig(format!("invalid cron `{expr}`: {m}"));
        let parts: Vec<&str> = expr.split_whitespace().collect();
        if parts.len() != 5 {
            return Err(bad("expected 5 fields"));
        }
        let mut fields: [Vec<bool>; 5] = Default::default();
        for (i, part) in parts.iter().enumerate() {
            let (lo, hi) = CRON_RANGES[i];
            let mut set = vec![false; (hi + 1) as usize];
            for item in part.split(',') {
                let (range, step) = match item.split_once('/') {
                    Some((r, s)) => (r, s.parse::<u32>().map_err(|_| bad("bad step"))?),
                    None => (item, 1),
                };
                if step == 0 {
                    return Err(bad("step cannot be 0"));
                }
                let (a, b) = if range == "*" {
                    (lo, hi)
                } else if let Some((a, b)) = range.split_once('-') {
                    (
                        a.parse().map_err(|_| bad("bad range"))?,
                        b.parse().map_err(|_| bad("bad range"))?,
                    )
                } else {
                    let v: u32 = range.parse().map_err(|_| bad("bad value"))?;
                    (v, if step > 1 { hi } else { v })
                };
                if a < lo || b > hi || a > b {
                    return Err(bad("value out of range"));
                }
                let mut v = a;
                while v <= b {
                    set[v as usize] = true;
                    v += step;
                }
            }
            fields[i] = set;
        }
        Ok(Self { fields })
    }

    /// Whether the minute starting at `unix_secs` (UTC) is due.
    pub fn is_due(&self, unix_secs: i64) -> bool {
        let days = unix_secs.div_euclid(86_400);
        let secs = unix_secs.rem_euclid(86_400);
        let (minute, hour) = ((secs / 60 % 60) as usize, (secs / 3600) as usize);
        let dow = ((days + 4).rem_euclid(7)) as usize; // 1970-01-01 was a Thursday
        // Civil date from days since epoch (Howard Hinnant's algorithm).
        let z = days + 719_468;
        let era = z.div_euclid(146_097);
        let doe = z - era * 146_097;
        let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
        let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
        let mp = (5 * doy + 2) / 153;
        let day = (doy - (153 * mp + 2) / 5 + 1) as usize;
        let month = (if mp < 10 { mp + 3 } else { mp - 9 }) as usize;
        self.fields[0][minute]
            && self.fields[1][hour]
            && self.fields[2][day]
            && self.fields[3][month]
            && self.fields[4][dow]
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn order_flow() -> Flow {
        serde_json::from_value(json!({
            "id": "new_order", "name": "New order", "version": 1,
            "trigger": {"type": "event", "collections": ["orders"], "actions": ["create"]},
            "start": "is_big",
            "nodes": {
                "is_big": {"op": "condition", "filter": {"total": {"_gt": 1000}},
                           "next": {"success": "approve", "failure": "sms"}},
                "approve": {"op": "wait_for_approval", "policy": "managers", "next": {"success": "sms"}},
                "sms": {"op": "send_sms", "to": "{{ $trigger.payload.phone }}",
                        "body": "طلبك رقم {{ $trigger.key }} تم استلامه",
                        "retry": {"attempts": 3, "backoff_ms": 500}, "next": {"failure": "log"}},
                "log": {"op": "log", "message": "sms failed"}
            }
        }))
        .unwrap()
    }

    #[test]
    fn valid_flow_passes() {
        order_flow().validate().unwrap();
    }

    #[test]
    fn rejects_cycles_dangling_edges_and_orphans() {
        let mut f = order_flow();
        f.nodes.get_mut("log").unwrap().next.success = Some("is_big".into());
        assert!(f.validate().unwrap_err().to_string().contains("cycle"));

        let mut f = order_flow();
        f.nodes.get_mut("log").unwrap().next.success = Some("nope".into());
        assert!(f.validate().is_err());

        let mut f = order_flow();
        f.nodes.insert(
            "orphan".into(),
            serde_json::from_value(json!({"op": "log", "message": "x"})).unwrap(),
        );
        assert!(
            f.validate()
                .unwrap_err()
                .to_string()
                .contains("unreachable")
        );
    }

    #[test]
    fn blocking_flows_cannot_pause() {
        let mut f = order_flow();
        f.trigger = Trigger::Event {
            collections: vec!["orders".into()],
            actions: vec![Action::Create],
            blocking: true,
        };
        assert!(f.validate().is_err());
    }

    #[test]
    fn retries_then_takes_failure_branch() {
        let f = order_flow();
        let fail = |attempt| StepResult::Failed {
            error: "timeout".into(),
            attempt,
        };
        assert_eq!(
            next_step(&f, "sms", &fail(1)),
            Next::RetryAfter {
                node: "sms".into(),
                delay_ms: 1000,
                attempt: 2
            }
        );
        assert_eq!(next_step(&f, "sms", &fail(3)), Next::Run("log".into()));
        assert_eq!(
            next_step(&f, "is_big", &StepResult::Matched(false)),
            Next::Run("sms".into())
        );
        assert_eq!(
            next_step(&f, "log", &StepResult::Ok(Value::Null)),
            Next::Done
        );
    }

    #[test]
    fn cron_expressions() {
        let every_15 = Cron::parse("*/15 * * * *").unwrap();
        assert!(every_15.is_due(0));
        assert!(!every_15.is_due(60));
        assert!(every_15.is_due(900));
        // 2026-12-07 is a Monday. 09:30 UTC = 1796635800.
        let weekday_morning = Cron::parse("30 9 * * 1-5").unwrap();
        assert!(weekday_morning.is_due(1_796_635_800));
        assert!(
            !weekday_morning.is_due(1_796_635_800 - 2 * 86_400),
            "Saturday"
        );
        let monthly = Cron::parse("0 0 1 * *").unwrap();
        assert!(monthly.is_due(1_798_761_600), "2027-01-01 00:00 UTC");
        assert!(Cron::parse("61 * * * *").is_err());
        assert!(Cron::parse("* * *").is_err());
    }

    #[test]
    fn durations() {
        assert_eq!(parse_duration_ms("10m").unwrap(), 600_000);
        assert_eq!(parse_duration_ms("3d").unwrap(), 259_200_000);
        assert!(parse_duration_ms("0s").is_err());
        assert!(parse_duration_ms("1y").is_err());
    }

    #[test]
    fn validates_scripts() {
        let mut f = order_flow();
        f.nodes.get_mut("log").unwrap().operation = Operation::Script {
            language: "js".into(),
            source: String::new(),
        };
        assert!(
            f.validate()
                .unwrap_err()
                .to_string()
                .contains("script `log`")
        );
        f.nodes.get_mut("log").unwrap().operation = Operation::Script {
            language: "javascript".into(),
            source: "return { total: input.$trigger.payload.qty * 2 }".into(),
        };
        assert!(f.validate().is_ok());
    }

    #[test]
    fn renders_templates_type_preserving() {
        let ctx = json!({"$trigger": {"key": 42, "payload": {"phone": "+966500000000", "qty": 3}}});
        assert_eq!(render(&json!("{{ $trigger.payload.qty }}"), &ctx), json!(3));
        assert_eq!(
            render(&json!("طلب {{ $trigger.key }}"), &ctx),
            json!("طلب 42")
        );
        assert_eq!(
            render(&json!({"to": ["{{$trigger.payload.phone}}"]}), &ctx),
            json!({"to": ["+966500000000"]})
        );
        assert_eq!(render(&json!("{{ missing.path }}"), &ctx), Value::Null);
    }

    #[test]
    fn webhook_signature_matches_openssl() {
        // printf '1700000000.{"a":1}' | openssl dgst -sha256 -hmac secret
        assert_eq!(
            webhook_signature("secret", 1_700_000_000, br#"{"a":1}"#),
            "sha256=49f24e537407743fa4a0242bb63b94b9a47ee99cbbe071ccd8a22550ae411686"
        );
    }

    #[test]
    fn webhook_flows_cannot_sign() {
        let mut f: Flow = serde_json::from_value(serde_json::json!({
            "name": "x", "start": "s",
            "trigger": {"type": "webhook"},
            "nodes": {"s": {"op": "request", "method": "POST", "url": "https://a.test", "sign": true}}
        }))
        .unwrap();
        assert!(f.validate().is_err());
        f.trigger = Trigger::Event {
            collections: vec!["posts".into()],
            actions: vec![Action::Create],
            blocking: false,
        };
        assert!(f.validate().is_ok());
    }
}
