//! `/admin/logs`: the request log, for platform super admins only. Rows span
//! every tenant, so tenant admins cannot read them.
use laravel::prelude::*;
use serde_json::{Value, json};
use sqlx::AssertSqlSafe;
use sqlx::types::chrono::{DateTime, Utc};

use crate::http::handlers::access::require_platform;
use crate::models::Admin;
use crate::services::engine::Engine;

fn db(e: sqlx::Error) -> laravel::Error {
    laravel::Error::msg(e.to_string())
}

#[laravel::query]
pub struct LogParams {
    status: Option<String>,
    route: Option<String>,
    actor: Option<String>,
    from: Option<String>,
    to: Option<String>,
    limit: Option<i64>,
    offset: Option<i64>,
}

fn time(raw: &Option<String>, name: &str) -> laravel::Result<Option<DateTime<Utc>>> {
    match raw.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        None => Ok(None),
        Some(s) => DateTime::parse_from_rfc3339(s)
            .map(|t| Some(t.with_timezone(&Utc)))
            .map_err(|_| laravel::abort_with(422, format!("`{name}` must be an RFC 3339 time"))),
    }
}

/// Every filter is a bind parameter; an absent filter is NULL and matches all.
const FILTER: &str = "($1::int IS NULL OR status BETWEEN $1::int AND $2::int)
    AND ($3::text IS NULL OR route LIKE $3)
    AND ($4::text IS NULL OR actor = $4)
    AND ($5::timestamptz IS NULL OR created_at >= $5)
    AND ($6::timestamptz IS NULL OR created_at < $6)";

/// `GET /admin/logs?status=&route=&actor=&from=&to=&limit=&offset=`
pub async fn index(
    Authenticated(admin): Authenticated<Admin>,
    engine: Inject<Engine>,
    Query(p): Query<LogParams>,
) -> laravel::Result<Json<Value>> {
    require_platform(&admin)?;
    let status = match p.status.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        None => None,
        Some(s) => Some(
            majan_core::metrics::status_filter(s)
                .ok_or_else(|| laravel::abort_with(422, "`status` is a code (404), a class (4xx) or `error`"))?,
        ),
    };
    let route = p.route.as_deref().map(str::trim).filter(|s| !s.is_empty()).map(|s| {
        format!(
            "%{}%",
            s.chars()
                .take(200)
                .collect::<String>()
                .replace('\\', "\\\\")
                .replace('%', "\\%")
                .replace('_', "\\_")
        )
    });
    let actor = match p.actor.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        None => None,
        Some(a) if majan_core::metrics::valid_actor(a) => Some(a.to_owned()),
        Some(_) => laravel::abort!(422, "`actor` is `public`, `admin:<id>`, `user:<id>` or `key:<id>`"),
    };
    let from = time(&p.from, "from")?;
    let to = time(&p.to, "to")?;
    let limit = p.limit.unwrap_or(50).clamp(1, 200);
    let offset = p.offset.unwrap_or(0).clamp(0, 1_000_000);

    let data: sqlx::types::Json<Value> = sqlx::query_scalar(AssertSqlSafe(format!(
        "SELECT COALESCE(json_agg(t), '[]'::json) FROM (
           SELECT id, created_at, method, route, status, duration_ms, actor, tenant_id, ip, request_id
           FROM majan_request_logs WHERE {FILTER} ORDER BY created_at DESC, id DESC LIMIT $7 OFFSET $8) t"
    )))
    .bind(status.map(|s| s.0))
    .bind(status.map(|s| s.1))
    .bind(&route)
    .bind(&actor)
    .bind(from)
    .bind(to)
    .bind(limit)
    .bind(offset)
    .fetch_one(engine.pool())
    .await
    .map_err(db)?;
    let total: i64 = sqlx::query_scalar(AssertSqlSafe(format!(
        "SELECT COUNT(*) FROM majan_request_logs WHERE {FILTER}"
    )))
    .bind(status.map(|s| s.0))
    .bind(status.map(|s| s.1))
    .bind(&route)
    .bind(&actor)
    .bind(from)
    .bind(to)
    .fetch_one(engine.pool())
    .await
    .map_err(db)?;
    Ok(Json(json!({
        "data": data.0,
        "meta": { "total": total, "limit": limit, "offset": offset, "retention_days": crate::services::observability::retention_days() },
    })))
}

/// `GET /admin/logs/summary`: the last 24 hours, overall and per route
/// (requests, 4xx, 5xx, average and p95 latency).
pub async fn summary(
    Authenticated(admin): Authenticated<Admin>,
    engine: Inject<Engine>,
) -> laravel::Result<Json<Value>> {
    require_platform(&admin)?;
    let totals: sqlx::types::Json<Value> = sqlx::query_scalar(
        "SELECT json_build_object(
           'requests', COUNT(*),
           'client_errors', COUNT(*) FILTER (WHERE status BETWEEN 400 AND 499),
           'errors', COUNT(*) FILTER (WHERE status >= 500),
           'p95_ms', COALESCE(percentile_cont(0.95) WITHIN GROUP (ORDER BY duration_ms), 0))
         FROM majan_request_logs WHERE created_at >= now() - interval '24 hours'",
    )
    .fetch_one(engine.pool())
    .await
    .map_err(db)?;
    let routes: sqlx::types::Json<Value> = sqlx::query_scalar(
        "SELECT COALESCE(json_agg(t ORDER BY t.requests DESC), '[]'::json) FROM (
           SELECT route, method, COUNT(*) AS requests,
             COUNT(*) FILTER (WHERE status BETWEEN 400 AND 499) AS client_errors,
             COUNT(*) FILTER (WHERE status >= 500) AS errors,
             round(avg(duration_ms)::numeric, 1) AS avg_ms,
             percentile_cont(0.95) WITHIN GROUP (ORDER BY duration_ms) AS p95_ms
           FROM majan_request_logs WHERE created_at >= now() - interval '24 hours'
           GROUP BY route, method ORDER BY COUNT(*) DESC LIMIT 50) t",
    )
    .fetch_one(engine.pool())
    .await
    .map_err(db)?;
    Ok(Json(json!({ "totals": totals.0, "routes": routes.0 })))
}
