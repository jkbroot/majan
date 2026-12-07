//! Guarded outgoing GETs for documents named by others: Client ID Metadata
//! Documents (MCP OAuth) and the plugin marketplace.
//!
//! - https only, unless the caller allows private addresses (local tests);
//! - every resolved address checked, then pinned, so a second DNS answer
//!   cannot point the connection elsewhere;
//! - no redirects: a 3xx is a failure;
//! - no proxies from the environment (`HTTP(S)_PROXY` would bypass the pinning);
//! - no credentials in the URL;
//! - one deadline for the whole exchange, body included;
//! - a byte cap checked against `Content-Length` and while reading.

use std::time::Duration;

use futures::StreamExt;
use laravel::http::client;
use laravel::time::ToSpan;

/// What a fetch may do.
#[derive(Debug, Clone, Copy)]
pub struct Guard {
    /// Allows http and private, loopback and link-local addresses.
    pub allow_private: bool,
    /// Total deadline for one fetch: resolving, connecting, headers and the whole body.
    pub timeout: Duration,
    pub max_bytes: u64,
    pub accept: &'static str,
}

/// GETs `url` under `guard` and returns the exact body bytes of a 200.
/// Errors are short and safe to show to a platform admin.
pub async fn get(url: &str, guard: Guard) -> Result<Vec<u8>, String> {
    match tokio::time::timeout(guard.timeout, get_inner(url, guard)).await {
        Ok(r) => r,
        Err(_) => Err("the request timed out".into()),
    }
}

async fn get_inner(url: &str, guard: Guard) -> Result<Vec<u8>, String> {
    let parsed = url::Url::parse(url).map_err(|_| "invalid URL".to_owned())?;
    let scheme_ok = parsed.scheme() == "https" || (guard.allow_private && parsed.scheme() == "http");
    if !scheme_ok {
        return Err("only https URLs are fetched".into());
    }
    if !parsed.username().is_empty() || parsed.password().is_some() {
        return Err("URLs with credentials are not fetched".into());
    }
    // IPv6 literals come bracketed; resolve and pin the bare address.
    let host = parsed
        .host_str()
        .ok_or("no host")?
        .trim_start_matches('[')
        .trim_end_matches(']')
        .to_owned();
    let port = parsed.port_or_known_default().unwrap_or(443);
    let addrs: Vec<std::net::SocketAddr> = tokio::net::lookup_host((host.as_str(), port))
        .await
        .map_err(|e| format!("cannot resolve host: {e}"))?
        .collect();
    if addrs.is_empty() {
        return Err("cannot resolve host".into());
    }
    if !guard.allow_private && addrs.iter().any(|a| super::flows::is_private(a.ip())) {
        return Err("private addresses are not allowed".into());
    }
    let pin_host = host.clone();
    let res = client::get(url)
        .header("accept", guard.accept)
        .timeout((guard.timeout.as_millis() as i64).milliseconds())
        .configure_transport(move |t| {
            t.no_proxy()
                .redirect(client::reqwest::redirect::Policy::none())
                .resolve_to_addrs(&pin_host, &addrs)
        })
        .stream()
        .await
        .map_err(|e| format!("request failed: {e}"))?;
    let status = res.status().as_u16();
    if (300..400).contains(&status) {
        return Err(format!("HTTP {status}: redirects are not followed"));
    }
    if status != 200 {
        return Err(format!("HTTP {status}"));
    }
    let declared = res.header("content-length").and_then(|v| v.trim().parse::<u64>().ok());
    if declared.is_some_and(|n| n > guard.max_bytes) {
        return Err(format!("the response is larger than {} bytes", guard.max_bytes));
    }
    let mut body = Vec::with_capacity(declared.unwrap_or(0).min(guard.max_bytes) as usize);
    let mut chunks = res.chunks();
    while let Some(chunk) = chunks.next().await {
        let chunk = chunk.map_err(|e| format!("reading the response failed: {e}"))?;
        if body.len() as u64 + chunk.len() as u64 > guard.max_bytes {
            return Err(format!("the response is larger than {} bytes", guard.max_bytes));
        }
        body.extend_from_slice(&chunk);
    }
    Ok(body)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn guard(allow_private: bool) -> Guard {
        Guard {
            allow_private,
            timeout: Duration::from_secs(2),
            max_bytes: 1024,
            accept: "application/json",
        }
    }

    #[tokio::test]
    async fn refuses_plain_http_unless_private_is_allowed() {
        assert!(
            get("http://example.com/x", guard(false))
                .await
                .unwrap_err()
                .contains("https")
        );
        assert!(
            get("ftp://example.com/x", guard(true))
                .await
                .unwrap_err()
                .contains("https")
        );
        assert!(get("not a url", guard(true)).await.unwrap_err().contains("invalid"));
        assert!(
            get("https://u:p@example.com/x", guard(false))
                .await
                .unwrap_err()
                .contains("credentials")
        );
        assert!(
            get("http://u@example.com/x", guard(true))
                .await
                .unwrap_err()
                .contains("credentials")
        );
    }

    #[tokio::test]
    async fn refuses_private_addresses() {
        for url in [
            "https://127.0.0.1/x",
            "https://10.0.0.1/x",
            "https://[::1]/x",
            "https://169.254.169.254/x",
        ] {
            assert!(get(url, guard(false)).await.unwrap_err().contains("private"), "{url}");
        }
    }
}
