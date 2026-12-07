//! The flow `script` step: what a script may be and how much it may use.
//!
//! Scripts run in a WebAssembly sandbox on the server (a JavaScript engine
//! compiled to WASM). The sandbox has no network, files, environment or real
//! clock and randomness, so a script is a pure function of its input: a
//! retried step gives the same answer. This module only holds the rules, so
//! they are tested without running WASM.

use crate::error::{CoreError, CoreResult};

/// Languages a script may be written in.
pub const LANGUAGES: &[&str] = &["javascript"];
/// Largest script source accepted on save.
pub const MAX_SOURCE_BYTES: usize = 64 * 1024;
/// Largest input (the run context, as JSON) handed to a script.
pub const MAX_INPUT_BYTES: usize = 1024 * 1024;
/// Largest result a script may return (as JSON).
pub const MAX_OUTPUT_BYTES: usize = 1024 * 1024;
/// Linear memory a script may grow to.
pub const MAX_MEMORY_BYTES: usize = 128 * 1024 * 1024;
/// Wall-clock budget when the step sets no `timeout_ms`.
pub const DEFAULT_TIMEOUT_MS: u64 = 2_000;
/// Upper bound for a step's `timeout_ms`.
pub const MAX_TIMEOUT_MS: u64 = 10_000;
/// Deterministic CPU budget (WASM fuel), independent of machine speed.
pub const FUEL: u64 = 20_000_000_000;

/// Canonical language name, accepting the `js` alias.
pub fn language(name: &str) -> Option<&'static str> {
    match name.trim().to_ascii_lowercase().as_str() {
        "javascript" | "js" => Some("javascript"),
        _ => None,
    }
}

/// Checks a script before a flow is saved.
pub fn validate(language_name: &str, source: &str) -> CoreResult<()> {
    if language(language_name).is_none() {
        return Err(CoreError::InvalidConfig(format!(
            "script language must be one of: {}",
            LANGUAGES.join(", ")
        )));
    }
    if source.trim().is_empty() {
        return Err(CoreError::InvalidConfig("script source is empty".into()));
    }
    if source.len() > MAX_SOURCE_BYTES {
        return Err(CoreError::InvalidConfig(format!(
            "script source is larger than {MAX_SOURCE_BYTES} bytes"
        )));
    }
    Ok(())
}

/// The wall-clock budget for one run: the step's timeout, capped.
pub fn timeout_ms(step_timeout_ms: Option<u64>) -> u64 {
    step_timeout_ms
        .unwrap_or(DEFAULT_TIMEOUT_MS)
        .clamp(1, MAX_TIMEOUT_MS)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn languages_and_sizes() {
        assert_eq!(language(" JS "), Some("javascript"));
        assert_eq!(language("python"), None);
        assert!(validate("javascript", "return 1").is_ok());
        assert!(validate("lua", "return 1").is_err());
        assert!(validate("js", "   ").is_err());
        assert!(validate("js", &"x".repeat(MAX_SOURCE_BYTES + 1)).is_err());
    }

    #[test]
    fn timeouts_are_capped() {
        assert_eq!(timeout_ms(None), DEFAULT_TIMEOUT_MS);
        assert_eq!(timeout_ms(Some(60_000)), MAX_TIMEOUT_MS);
        assert_eq!(timeout_ms(Some(0)), 1);
    }
}
