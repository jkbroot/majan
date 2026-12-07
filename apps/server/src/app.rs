use laravel::foundation::ApplicationBuilder;
use laravel::http::middleware::{ConvertEmptyStringsToNull, Throttle, TrimStrings, TrustHosts};
use laravel::{Application, model};

use crate::http::middleware::{extension_caller, security_headers, tidy_input, trust_hosts};
use crate::services::observability::observe;
use crate::models::User;
use crate::routes;

laravel::db::migrations!(fn migrations = "database/migrations");

pub fn configure() -> ApplicationBuilder {
    Application::configure()
        .with_migrations(migrations())
        // A branch database makes this process a branch (muted effects), and
        // one that shares its parent's APP_KEY or Redis refuses to start.
        .booted(|_| crate::services::branches::boot())
        .with_auth(|auth, _| {
            // Session guard is only required by the framework; the API uses token guards.
            auth.session::<model::Users<User>>();
        })
        .with_routing(|routing, _| {
            routing
                .routes(routes::api::root)
                .api(routes::api::routes)
                .api_prefix("/api/v1")
                .channels(routes::channels::routes)
                .health("/up");
        })
        .with_middleware(|middleware, _| {
            // Behind a reverse proxy, the client address comes from X-Forwarded-For
            // only when the proxy is trusted; otherwise every client shares the
            // proxy's address (throttles, IP rules in policies, audit log).
            let proxies = env_list("MAJAN_TRUSTED_PROXIES");
            if !proxies.is_empty()
                && let Err(e) = middleware.try_trust_proxies(proxies.iter())
            {
                tracing::warn!("MAJAN_TRUSTED_PROXIES ignored: {e}");
            }
            let per_minute = std::env::var("MAJAN_API_RATE_PER_MINUTE")
                .ok()
                .and_then(|v| v.trim().parse::<u32>().ok())
                .filter(|n| *n >= 60)
                .unwrap_or(600);
            // Content is stored as sent; `tidy_input` trims everything else.
            middleware.remove::<TrimStrings>();
            middleware.remove::<ConvertEmptyStringsToNull>();
            // Custom tenant domains are trusted too (`http::middleware::trust_hosts`).
            middleware.remove::<TrustHosts>();
            middleware.append(trust_hosts);
            middleware.api(|api| {
                // Outermost, so throttled and refused requests are measured too.
                api.append(observe)
                    .append(tidy_input)
                    .append(security_headers)
                    .append(Throttle::per_minute(per_minute))
                    .append(crate::services::tenancy::resolve_tenant)
                    .append(extension_caller);
            });
        })
}

pub fn create() -> Application {
    configure().create()
}

fn env_list(key: &str) -> Vec<String> {
    std::env::var(key)
        .unwrap_or_default()
        .split(',')
        .map(|s| s.trim().to_owned())
        .filter(|s| !s.is_empty())
        .collect()
}
