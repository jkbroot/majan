//! Server-sent change events for the panel and for app clients.
//!
//! Clients connect with `fetch` and their bearer token (EventSource cannot
//! send headers, and tokens must not go in URLs). A connection lives a few
//! minutes and then ends without an end event, so the client reconnects with
//! fresh permissions; revoked tokens and changed policies apply on reconnect.

use std::time::Duration;

use laravel::http::Json;
use laravel::http::sse::{Event as SseEvent, EventStream};
use laravel::prelude::*;
use tokio::sync::broadcast::error::RecvError;

use crate::http::handlers::items::{admin_principal, app_principal};
use crate::models::Admin;
use crate::services::access;
use crate::services::engine::Engine;
use crate::services::realtime::{self, Audience, Slot};

const LIFETIME: Duration = Duration::from_secs(300);

fn stream(audience: Audience, slot: Slot) -> EventStream {
    let mut rx = realtime::receiver();
    EventStream::channel(async move |sse| {
        let _slot = slot;
        sse.send(SseEvent::new("ready", Json(serde_json::json!({ "reconnect_ms": 3000 })))).await?;
        let deadline = tokio::time::sleep(LIFETIME);
        tokio::pin!(deadline);
        loop {
            tokio::select! {
                _ = &mut deadline => return Ok(()),
                msg = rx.recv() => match msg {
                    Ok(event) => {
                        if let Some((name, data)) = audience.view(&event) {
                            sse.send(SseEvent::new(name, Json(data))).await?;
                        }
                    }
                    // Too slow to keep up: tell the client to refetch everything.
                    Err(RecvError::Lagged(_)) => sse.send(SseEvent::new("resync", Json(serde_json::json!({})))).await?,
                    Err(RecvError::Closed) => return Ok(()),
                },
            }
        }
    })
    .without_end_event()
    .with_header("x-accel-buffering", "no")
    .with_header("cache-control", "no-cache")
}

fn slot() -> laravel::Result<Slot> {
    Slot::acquire().ok_or_else(|| laravel::abort_with(503, "too many realtime connections"))
}

/// `GET /admin/realtime`: events for the signed-in admin.
pub async fn admin(Authenticated(admin): Authenticated<Admin>, engine: Inject<Engine>, request: Request) -> laravel::Result<EventStream> {
    let principal = admin_principal(&admin);
    let ip = request.ip().to_string();
    let access = access::resolve(&engine, &principal, Some(&ip)).await?;
    Ok(stream(Audience::new(&principal, &access, crate::services::tenancy::current_tenant()), slot()?))
}

/// `GET /realtime`: events for an app user (or the public role without a token).
pub async fn app(engine: Inject<Engine>, request: Request) -> laravel::Result<EventStream> {
    let principal = app_principal(&request).await?;
    let ip = request.ip().to_string();
    let access = access::resolve(&engine, &principal, Some(&ip)).await?;
    let audience = Audience::new(&principal, &access, crate::services::tenancy::current_tenant());
    if !audience.full && audience.readable.is_empty() {
        laravel::abort!(403, "nothing to listen to");
    }
    Ok(stream(audience, slot()?))
}
