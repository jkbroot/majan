use laravel::config;
use laravel::config::cors::{Allowed, Cors};
use laravel::config::Env;
use laravel::time::ToSpan;

/// Only the configured panel/app origins may call the API from a browser.
#[config::section]
fn cors(env: &Env) -> Cors {
    let origins: Vec<laravel::http::HeaderValue> = env
        .get::<String>("MAJAN_CORS_ORIGINS")
        .unwrap_or_else(|| "http://localhost:5173".to_owned())
        .split(',')
        .map(|s| s.trim().to_owned())
        .filter(|s| !s.is_empty())
        .filter_map(|s| laravel::http::HeaderValue::from_str(&s).ok())
        .collect();
    Cors {
        paths: vec!["api/*".to_owned()],
        methods: Allowed::Any,
        origins: Allowed::Only(origins),
        origin_patterns: Vec::new(),
        headers: Allowed::Any,
        exposed_headers: Vec::new(),
        max_age: Some(600.seconds().into()),
        credentials: false,
    }
}
