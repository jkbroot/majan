//! Panel extensions: the sandboxed frame documents and the list the panel reads.
use laravel::prelude::*;
use serde_json::{Value, json};

use crate::models::Admin;
use crate::services::engine::Engine;
use crate::services::panel_extensions;

/// `GET /extensions/{plugin}/{kind}/{name}`: the frame document of an entry
/// of an installed, enabled plugin. Public (an iframe sends no token), so a
/// source must hold no secrets. The CSP sandboxes it into an opaque origin
/// and blocks fetches (navigation and WebRTC are not blocked); it reaches
/// the panel's data only through the bridge.
pub async fn frame(
    engine: Inject<Engine>,
    Params((plugin, kind, name)): Params<(String, String, String)>,
    request: Request,
) -> laravel::Result<Response> {
    // Browsers say how and from where the document is fetched: only the
    // panel's own frames get it (a top-level visit or another site's frame
    // does not). Clients that send neither header are not browsers.
    let header = |n: &str| request.header(n).map(str::to_ascii_lowercase);
    if header("sec-fetch-dest").is_some_and(|d| d != "iframe")
        || header("sec-fetch-site").is_some_and(|s| s != "same-origin")
    {
        laravel::abort!(404);
    }
    let source = panel_extensions::source(&engine, &plugin, &kind, &name)
        .await?
        .or_abort(404)?;
    let nonce = panel_extensions::nonce();
    Ok((
        [
            ("content-type", "text/html; charset=utf-8".to_owned()),
            ("content-security-policy", panel_extensions::csp(&nonce)),
            ("x-content-type-options", "nosniff".to_owned()),
            ("cache-control", "no-store".to_owned()),
            ("referrer-policy", "no-referrer".to_owned()),
            ("cross-origin-resource-policy", "same-origin".to_owned()),
            // For browsers without `frame-ancestors`; the panel embeds it.
            ("x-frame-options", "SAMEORIGIN".to_owned()),
        ],
        panel_extensions::document(&source, &nonce),
    )
        .into_response())
}

/// `GET /admin/extensions`: entries of enabled plugins, for any panel admin.
pub async fn index(_: Authenticated<Admin>, engine: Inject<Engine>) -> laravel::Result<Json<Value>> {
    Ok(Json(json!({ "data": panel_extensions::entries(&engine).await? })))
}
