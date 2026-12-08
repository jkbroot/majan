//! WebSocket endpoints: `GET /ws` (app users and the public role) and
//! `GET /admin/ws` (panel admins). The protocol lives in `services/sockets.rs`.

use axum::extract::FromRequestParts;
use axum::extract::ws::{WebSocket, WebSocketUpgrade};
use laravel::prelude::*;
use majan_core::channel as ch;

use crate::services::sockets::{self, Conn, Kind, SocketSlot};

async fn open(request: Request, kind: Kind) -> laravel::Result<axum::response::Response> {
    if !sockets::origin_allowed(&request) {
        laravel::abort!(403, "origin not allowed");
    }
    let ip = request.ip().to_string();
    let (mut parts, body) = request.into_http().into_parts();
    let upgrade = WebSocketUpgrade::from_request_parts(&mut parts, &())
        .await
        .map_err(|_| laravel::abort_with(426, "a WebSocket upgrade is required"))?;
    let slot = SocketSlot::acquire(&ip).ok_or_else(|| laravel::abort_with(503, "too many WebSocket connections"))?;
    // The guards run later against this request (with the token from the
    // first message), in its context.
    let request = Request::from_http(axum::http::Request::from_parts(parts, body));
    let (tx, rx) = tokio::sync::oneshot::channel::<WebSocket>();
    // `laravel::task::spawn` keeps the request's context (database, Redis,
    // settings); the upgrade callback itself runs without it.
    drop(laravel::task::spawn(async move {
        if let Ok(socket) = rx.await {
            sockets::serve(socket, Conn::new(request, kind, ip), slot).await;
        }
    }));
    Ok(upgrade
        .max_message_size(ch::MAX_MESSAGE_BYTES)
        .max_frame_size(ch::MAX_MESSAGE_BYTES)
        .on_upgrade(move |socket| async move {
            drop(tx.send(socket));
        }))
}

/// `GET /ws`
pub async fn app(request: Request) -> laravel::Result<axum::response::Response> {
    open(request, Kind::App).await
}

/// `GET /admin/ws`
pub async fn admin(request: Request) -> laravel::Result<axum::response::Response> {
    open(request, Kind::Admin).await
}
