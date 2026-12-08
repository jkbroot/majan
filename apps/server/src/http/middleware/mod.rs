use laravel::http::{Next, Request, Response, middleware};

/// Strict security headers for a JSON API.
#[middleware]
pub async fn security_headers(request: Request, next: Next) -> Response {
    let mut response = next.run(request).await;
    // Responses that choose their own caching keep it (image variants);
    // everything else must not be stored.
    let cache_set = response.headers().contains_key("cache-control");
    // A response that sets both its own framing header and its own policy
    // (the sandboxed panel extension frames, which the panel embeds) keeps
    // them; every other response gets the strict pair.
    let own_policy = response.headers().contains_key("x-frame-options")
        && response.headers().contains_key("content-security-policy");
    response = response
        .with_header("x-content-type-options", "nosniff")
        .with_header("referrer-policy", "no-referrer");
    if !own_policy {
        response = response
            .with_header("x-frame-options", "DENY")
            .with_header("content-security-policy", "default-src 'none'; frame-ancestors 'none'");
    }
    if !cache_set {
        response = response.with_header("cache-control", "no-store");
    }
    response
}

/// `X-Majan-Extension: <plugin>`: the panel's extension bridge names the
/// plugin a request comes from. The request is then narrowed in
/// `DataService` (no encrypted fields, no nested relation writes). A value
/// that is not a plain identifier is refused.
#[middleware]
pub async fn extension_caller(request: Request, next: Next) -> Response {
    if let Some(raw) = request.header("x-majan-extension") {
        let plain = !raw.is_empty()
            && raw.len() <= 63
            && raw
                .bytes()
                .enumerate()
                .all(|(i, b)| b == b'_' || b.is_ascii_alphabetic() || (i > 0 && b.is_ascii_digit()));
        if !plain {
            return laravel::prelude::IntoResponse::into_response(laravel::abort_with(
                403,
                "invalid X-Majan-Extension",
            ));
        }
        crate::services::panel_extensions::set_caller(raw);
    }
    next.run(request).await
}

/// Input the panel and clients send as content: item payloads (REST,
/// GraphQL, MCP). It is stored exactly as sent, so the framework's global
/// `TrimStrings` and `ConvertEmptyStringsToNull` are off (`app.rs`) and this
/// middleware applies the same two steps to every other route.
fn keeps_raw_input(path: &str) -> bool {
    let p = path.strip_prefix("/api/v1").unwrap_or(path);
    p.starts_with("/items/")
        || p.starts_with("/admin/items/")
        || matches!(p, "/graphql" | "/admin/graphql" | "/mcp")
}

/// Fields never trimmed, as in the framework's `TrimStrings`.
const PASSWORDS: [&str; 3] = ["password", "password_confirmation", "current_password"];

fn tidy(value: &mut serde_json::Value, keep: bool) {
    use serde_json::Value;
    match value {
        Value::String(s) => {
            if !keep {
                let t = s.trim_matches(|c: char| c.is_whitespace() || c == '\0');
                if t.len() != s.len() {
                    *s = t.to_owned();
                }
            }
            if s.is_empty() {
                *value = Value::Null;
            }
        }
        Value::Array(a) => a.iter_mut().for_each(|v| tidy(v, false)),
        Value::Object(o) => o.values_mut().for_each(|v| tidy(v, false)),
        _ => {}
    }
}

/// Trims strings and turns empty ones into `null`, except on content routes.
#[middleware]
pub async fn tidy_input(mut request: Request, next: Next) -> Response {
    if !keeps_raw_input(request.path()) {
        request.transform_input(|input| {
            for (k, v) in input.iter_mut() {
                tidy(v, PASSWORDS.contains(&k.as_str()));
            }
        });
    }
    next.run(request).await
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn content_routes_keep_their_input() {
        for p in ["/api/v1/items/posts", "/api/v1/admin/items/posts/1", "/admin/items/p/1/versions/draft", "/api/v1/graphql", "/api/v1/admin/graphql", "/api/v1/mcp"] {
            assert!(keeps_raw_input(p), "{p}");
        }
        for p in ["/api/v1/admin/collections", "/api/v1/auth/login", "/api/v1/itemsx", "/api/v1/admin/settings", "/api/v1/x/items/1"] {
            assert!(!keeps_raw_input(p), "{p}");
        }
    }

    #[test]
    fn tidy_trims_and_nulls_but_keeps_passwords() {
        let mut v = json!({"name": " a ", "e": "", "n": {"x": [" b ", ""]}});
        for (_, x) in v.as_object_mut().unwrap().iter_mut() {
            tidy(x, false);
        }
        assert_eq!(v, json!({"name": "a", "e": null, "n": {"x": ["b", null]}}));
        let mut p = json!(" secret ");
        tidy(&mut p, true);
        assert_eq!(p, json!(" secret "));
    }
}

/// Replaces the framework's `TrustHosts`: only the host in `APP_URL` and its
/// subdomains. Any other host is refused (400), so links built from the
/// request never point at a forged site. Like the framework, `local` and
/// `testing` skip it.
#[middleware]
pub async fn trust_hosts(request: Request, next: Next) -> Response {
    use laravel::config::app::Environment;
    use laravel::prelude::IntoResponse as _;
    let config = laravel::config::config();
    if matches!(config.app.env, Environment::Local | Environment::Testing) {
        return next.run(request).await;
    }
    let host = request.host().to_ascii_lowercase();
    let app_host = host_of_url(&config.app.url).to_ascii_lowercase();
    if is_under(&host, &app_host) {
        return next.run(request).await;
    }
    tracing::debug!(host, "untrusted host");
    laravel::abort_with(400, "Bad request.").into_response()
}

/// The host of a URL such as `APP_URL`, without scheme, port or path.
fn host_of_url(url: &str) -> &str {
    let authority = url.split_once("://").map_or(url, |(_, rest)| rest);
    let authority = authority.split(['/', '?', '#']).next().unwrap_or_default();
    let authority = authority.rsplit_once('@').map_or(authority, |(_, h)| h);
    match authority.strip_prefix('[') {
        Some(rest) => rest
            .split_once(']')
            .map_or(authority, |(ip, _)| &authority[..ip.len() + 2]),
        None => authority.split(':').next().unwrap_or_default(),
    }
}

/// Whether `host` is `parent` or one of its subdomains (case-insensitive;
/// no ports). `evilexample.com` is not under `example.com`.
fn is_under(host: &str, parent: &str) -> bool {
    if parent.is_empty() {
        return false;
    }
    let host = host.to_ascii_lowercase();
    let parent = parent.to_ascii_lowercase();
    host == parent
        || host
            .strip_suffix(&parent)
            .is_some_and(|rest| rest.len() >= 2 && rest.ends_with('.'))
}

#[cfg(test)]
mod host_tests {
    use super::*;

    #[test]
    fn hosts_of_urls() {
        assert_eq!(host_of_url("https://majan.example.com:8443/x"), "majan.example.com");
        assert_eq!(host_of_url("http://localhost:8080"), "localhost");
        assert_eq!(host_of_url("http://[::1]:8000"), "[::1]");
        assert_eq!(host_of_url("example.com"), "example.com");
    }

    #[test]
    fn hosts_under_parents() {
        assert!(is_under("example.com", "example.com"));
        assert!(is_under("A.Example.com", "example.com"));
        assert!(!is_under("evilexample.com", "example.com"));
        assert!(!is_under(".example.com", "example.com"));
        assert!(!is_under("example.com", ""));
    }
}
