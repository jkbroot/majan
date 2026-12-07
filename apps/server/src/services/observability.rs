//! Observability: Prometheus metrics, the request log and health checks.
//!
//! - A middleware on the API group times every matched request and records
//!   its route template (never the raw path), method and status class.
//! - The same middleware queues a short request-log row (no bodies, no query
//!   strings, no tokens) on a bounded channel; one background task writes
//!   rows in batches. A full channel drops the row and counts the drop, so a
//!   slow database never slows requests.
//! - Guards record who called (`admin:<id>`, `user:<id>`, `key:<id>`) in the
//!   request context; the middleware reads it after the handler ran.

use std::sync::OnceLock;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use laravel::http::{Next, Request, Response, middleware};
use majan_core::metrics::{self, HttpRegistry};
use sha2::{Digest, Sha256};
use tokio::sync::mpsc;

use super::engine;

const ACTOR: &str = "majan.actor";
/// Rows waiting to be written; more are dropped (and counted).
const QUEUE: usize = 10_000;
/// Rows per INSERT.
const BATCH: usize = 500;

static HTTP: HttpRegistry = HttpRegistry::new();

static FLOW_DONE: AtomicU64 = AtomicU64::new(0);
static FLOW_FAILED: AtomicU64 = AtomicU64::new(0);
static FLOW_WAITING: AtomicU64 = AtomicU64::new(0);

static LOG_WRITTEN: AtomicU64 = AtomicU64::new(0);
static LOG_DROPPED: AtomicU64 = AtomicU64::new(0);
static LOG_FAILED: AtomicU64 = AtomicU64::new(0);

/// Records who made the current request, for the request log.
pub fn set_actor(actor: String) {
    laravel::context::add_hidden(ACTOR, actor);
}

/// Counts a finished top-level flow run by its final status.
pub fn flow_finished(status: &str, ok: bool) {
    let counter = match (ok, status) {
        (true, "done") => &FLOW_DONE,
        (true, "waiting") => &FLOW_WAITING,
        _ => &FLOW_FAILED,
    };
    counter.fetch_add(1, Ordering::Relaxed);
}

/// Days request logs are kept (`MAJAN_REQUEST_LOG_DAYS`, default 14; 0 = off).
pub fn retention_days() -> u32 {
    static DAYS: OnceLock<u32> = OnceLock::new();
    *DAYS.get_or_init(|| metrics::log_retention_days(std::env::var("MAJAN_REQUEST_LOG_DAYS").ok().as_deref()))
}

// ---- request middleware ---------------------------------------------------------

#[derive(Debug)]
struct LogRow {
    method: String,
    route: String,
    status: i16,
    duration_ms: i32,
    actor: String,
    tenant_id: Option<i64>,
    ip: String,
    request_id: Option<String>,
}

/// Times API requests and queues their request-log row.
#[middleware]
pub async fn observe(request: Request, next: Next) -> Response {
    let started = Instant::now();
    let method = metrics::method_label(request.method().as_str());
    let route = request.current_route().map(|r| r.uri().to_owned());
    let ip = request.ip().to_string();
    // Client-supplied ids are cut and kept only when printable.
    let request_id = request
        .id()
        .map(|id| id.chars().take(64).collect::<String>())
        .filter(|id| id.chars().all(|c| c.is_ascii_graphic()));
    let response = next.run(request).await;
    let elapsed = started.elapsed();
    let status = response.status().as_u16();
    HTTP.observe(route.as_deref(), method, status, elapsed.as_secs_f64());
    if retention_days() > 0 {
        let actor = laravel::context::get_hidden::<String>(ACTOR).unwrap_or_else(|| "public".to_owned());
        enqueue(LogRow {
            method: method.to_owned(),
            route: metrics::route_label(route.as_deref()),
            status: status as i16,
            duration_ms: elapsed.as_millis().min(i32::MAX as u128) as i32,
            actor,
            tenant_id: super::tenancy::current_tenant().or_else(super::tenancy::requested),
            ip,
            request_id,
        });
    }
    response
}

static QUEUE_TX: OnceLock<mpsc::Sender<LogRow>> = OnceLock::new();

fn enqueue(row: LogRow) {
    let tx = QUEUE_TX.get_or_init(|| {
        let (tx, rx) = mpsc::channel(QUEUE);
        // Needs only the shared pool, not the request context.
        tokio::spawn(writer(rx));
        tx
    });
    if tx.try_send(row).is_err() {
        LOG_DROPPED.fetch_add(1, Ordering::Relaxed);
    }
}

async fn writer(mut rx: mpsc::Receiver<LogRow>) {
    let mut batch = Vec::with_capacity(BATCH);
    while rx.recv_many(&mut batch, BATCH).await > 0 {
        let n = batch.len() as u64;
        match write(&batch).await {
            Ok(()) => LOG_WRITTEN.fetch_add(n, Ordering::Relaxed),
            Err(e) => {
                tracing::warn!(error = %e, rows = n, "could not write request logs");
                LOG_FAILED.fetch_add(n, Ordering::Relaxed)
            }
        };
        batch.clear();
    }
}

async fn write(rows: &[LogRow]) -> laravel::Result<()> {
    let pool = engine::shared()?.pool();
    let col = |f: fn(&LogRow) -> String| rows.iter().map(f).collect::<Vec<_>>();
    sqlx::query(
        "INSERT INTO majan_request_logs (method, route, status, duration_ms, actor, tenant_id, ip, request_id)
         SELECT * FROM UNNEST($1::text[], $2::text[], $3::smallint[], $4::int[], $5::text[], $6::bigint[], $7::text[], $8::text[])",
    )
    .bind(col(|r| r.method.clone()))
    .bind(col(|r| r.route.clone()))
    .bind(rows.iter().map(|r| r.status).collect::<Vec<_>>())
    .bind(rows.iter().map(|r| r.duration_ms).collect::<Vec<_>>())
    .bind(col(|r| r.actor.clone()))
    .bind(rows.iter().map(|r| r.tenant_id).collect::<Vec<_>>())
    .bind(col(|r| r.ip.clone()))
    .bind(rows.iter().map(|r| r.request_id.clone()).collect::<Vec<_>>())
    .execute(pool)
    .await
    .map_err(|e| laravel::Error::msg(e.to_string()))?;
    Ok(())
}

/// Deletes request logs past their retention (all of them when the log is off).
pub async fn purge(engine: &engine::Engine) -> laravel::Result<u64> {
    let days = retention_days() as i32;
    let done = sqlx::query("DELETE FROM majan_request_logs WHERE created_at < now() - make_interval(days => $1)")
        .bind(days)
        .execute(engine.pool())
        .await
        .map_err(|e| laravel::Error::msg(e.to_string()))?;
    Ok(done.rows_affected())
}

// ---- metrics --------------------------------------------------------------------

/// Whether `Authorization: Bearer <token>` matches `MAJAN_METRICS_TOKEN`.
/// `None` when no token is configured (the endpoint is off).
pub fn metrics_authorized(bearer: Option<&str>) -> Option<bool> {
    let expected = std::env::var("MAJAN_METRICS_TOKEN")
        .ok()
        .filter(|t| !t.trim().is_empty())?;
    let Some(sent) = bearer else { return Some(false) };
    // Equal-length digests, compared in constant time.
    let a = Sha256::digest(expected.trim().as_bytes());
    let b = Sha256::digest(sent.as_bytes());
    Some(majan_core::auth::constant_time_eq(&a, &b))
}

/// The Prometheus text body.
pub fn render() -> String {
    let mut out = String::with_capacity(16 * 1024);
    HTTP.render(&mut out);

    metrics::family(
        &mut out,
        "majan_flow_runs_total",
        "counter",
        "Flow runs started by this process, by outcome.",
    );
    for (outcome, c) in [
        ("done", &FLOW_DONE),
        ("failed", &FLOW_FAILED),
        ("waiting", &FLOW_WAITING),
    ] {
        metrics::sample(
            &mut out,
            "majan_flow_runs_total",
            &[("outcome", outcome)],
            c.load(Ordering::Relaxed) as f64,
        );
    }

    metrics::family(
        &mut out,
        "majan_realtime_connections",
        "gauge",
        "Open realtime (SSE) connections.",
    );
    metrics::sample(
        &mut out,
        "majan_realtime_connections",
        &[],
        super::realtime::open_connections() as f64,
    );
    metrics::family(
        &mut out,
        "majan_websocket_connections",
        "gauge",
        "Open WebSocket connections.",
    );
    metrics::sample(
        &mut out,
        "majan_websocket_connections",
        &[],
        super::sockets::open_connections() as f64,
    );

    if let Ok(e) = engine::shared() {
        let pool = e.pool();
        metrics::family(
            &mut out,
            "majan_db_pool_connections",
            "gauge",
            "Connections of the data pool.",
        );
        metrics::sample(
            &mut out,
            "majan_db_pool_connections",
            &[("state", "open")],
            pool.size() as f64,
        );
        metrics::sample(
            &mut out,
            "majan_db_pool_connections",
            &[("state", "idle")],
            pool.num_idle() as f64,
        );
        metrics::family(
            &mut out,
            "majan_db_pool_max_connections",
            "gauge",
            "Size cap of the data pool.",
        );
        metrics::sample(
            &mut out,
            "majan_db_pool_max_connections",
            &[],
            pool.options().get_max_connections() as f64,
        );
    }

    metrics::family(
        &mut out,
        "majan_request_log_rows_total",
        "counter",
        "Request-log rows by what happened to them.",
    );
    for (result, c) in [
        ("written", &LOG_WRITTEN),
        ("dropped", &LOG_DROPPED),
        ("failed", &LOG_FAILED),
    ] {
        metrics::sample(
            &mut out,
            "majan_request_log_rows_total",
            &[("result", result)],
            c.load(Ordering::Relaxed) as f64,
        );
    }
    out
}

// ---- health ---------------------------------------------------------------------

const PROBE_TIMEOUT: Duration = Duration::from_millis(1500);

/// Whether the database and Redis answer within a short timeout. Failures
/// are logged; the caller only learns ready or not.
pub async fn ready() -> bool {
    let db = async {
        let pool = engine::shared()?.pool();
        sqlx::query_scalar::<_, i32>("SELECT 1")
            .fetch_one(pool)
            .await
            .map_err(|e| laravel::Error::msg(e.to_string()))?;
        Ok::<_, laravel::Error>(())
    };
    let redis = async {
        laravel::redis::exists("majan:ready")
            .await
            .map_err(|e| laravel::Error::msg(e.to_string()))?;
        Ok::<_, laravel::Error>(())
    };
    let (db, redis) = tokio::join!(
        tokio::time::timeout(PROBE_TIMEOUT, db),
        tokio::time::timeout(PROBE_TIMEOUT, redis)
    );
    let mut ok = true;
    for (name, result) in [("database", db), ("redis", redis)] {
        match result {
            Ok(Ok(())) => {}
            Ok(Err(e)) => {
                tracing::warn!(check = name, error = %e, "readiness check failed");
                ok = false;
            }
            Err(_) => {
                tracing::warn!(check = name, "readiness check timed out");
                ok = false;
            }
        }
    }
    ok
}
