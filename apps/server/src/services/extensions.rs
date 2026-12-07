//! Rust extension point for custom endpoints (`handler: {"type": "rust", "name": ...}`).
//!
//! To add one, write an async function below and register its name in
//! `call` and `exists`. It receives the validated input and the caller, and
//! must enforce any permission it needs (use `DataService` for data access).

use majan_core::permission::Principal;
use serde_json::{Map, Value, json};

/// Names of the compiled-in extensions.
pub fn exists(name: &str) -> bool {
    matches!(name, "server_time")
}

pub async fn call(name: &str, input: &Map<String, Value>, principal: &Principal) -> laravel::Result<Value> {
    match name {
        "server_time" => Ok(json!({
            "unix": std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0),
            "caller": principal.role(),
            "input": input,
        })),
        _ => Err(laravel::abort_with(501, format!("no Rust extension named `{name}`"))),
    }
}
