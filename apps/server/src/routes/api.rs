//! Versioned JSON API. Mounted under `/api/v1` (see `src/app.rs`).
//!
//! - `/admin/*`  panel API, guarded by panel tokens only
//! - `/auth/*`, `/items/*`, `/graphql`  application API, guarded by app-user tokens only
use laravel::auth::Authenticate;
use laravel::http::middleware::{LimitBody, LimitUploads, Throttle, Timeout};
use laravel::prelude::*;

use crate::http::guards::{AdminTokens, AppTokens};
use crate::http::handlers::{
    access, activity, admin_auth, app_auth, assets, assistant, bookmarks, branches, collections, email_auth, endpoints, files,
    flows, graphql, insights, items, logs, marketplace, mcp, mcp_oauth, notifications, oauth, oidc, panel_extensions, panels,
    passkeys, plugins, realtime, schema, settings, system, tenants, transfer, translations, uploads, users, ws,
};

/// Probes and metrics, outside the API group: no throttle, tenant resolution
/// or request log. The trusted-hosts check still applies.
pub fn root(route: &mut Router) {
    route.get("/health", system::health);
    route.get("/ready", system::ready);
    route.get("/metrics", system::metrics);
    // OAuth discovery for MCP clients (404 while MCP OAuth is off).
    route.get("/.well-known/oauth-protected-resource", mcp_oauth::resource_metadata);
    route.get("/.well-known/oauth-protected-resource/api/v1/mcp", mcp_oauth::resource_metadata);
    route.get("/.well-known/oauth-authorization-server", mcp_oauth::server_metadata);
    // OpenID Connect discovery (404 while the provider is off).
    route.get("/.well-known/openid-configuration", oidc::discovery);
    // Caddy's on-demand TLS check for tenant domains (not proxied publicly).
    route.get(crate::http::middleware::TLS_ASK_PATH, tenants::tls_ask);
}

/// Body limit of a plugin manifest upload.
const PLUGIN_BODY_MB: usize = 8;
/// Body limit of an imported template (it may carry plugins).
const TEMPLATE_BODY_MB: usize = 16;

pub fn routes(route: &mut Router) {
    route.get("/server/info", system::info);
    // WebSockets authenticate in their first message (see services/sockets.rs).
    route.get("/ws", ws::app).middleware(Throttle::per_minute(60).bucket("ws"));
    route.get("/admin/ws", ws::admin).middleware(Throttle::per_minute(60).bucket("ws"));

    // Panel
    route
        .post("/admin/auth/login", admin_auth::login)
        .middleware(Throttle::per_minute(5).bucket("admin-login"));
    route.get("/admin/auth/providers", admin_auth::providers);
    route
        .post("/admin/auth/oauth/{provider}/start", admin_auth::sso_start)
        .middleware(Throttle::per_minute(20).bucket("admin-sso"));
    route
        .post("/admin/auth/oauth/exchange", admin_auth::sso_exchange)
        .middleware(Throttle::per_minute(5).bucket("admin-login"));
    route
        .post("/admin/auth/2fa/verify", admin_auth::verify)
        .middleware(Throttle::per_minute(10).bucket("admin-2fa"));
    route.middleware(Authenticate::via::<AdminTokens>()).group(|route| {
        route.get("/admin/auth/me", admin_auth::me);
        route.post("/admin/auth/logout", admin_auth::logout);
        route.post("/admin/auth/2fa/setup", admin_auth::setup);
        route
            .post("/admin/auth/2fa/enable", admin_auth::enable)
            .middleware(Throttle::per_minute(10).bucket("admin-2fa-manage"));
        route
            .post("/admin/auth/2fa/disable", admin_auth::disable)
            .middleware(Throttle::per_minute(10).bucket("admin-2fa-manage"));
        route.get("/admin/openapi.json", collections::openapi);
        route.get("/admin/collections", collections::index);
        route.get("/admin/interfaces", collections::interfaces);
        route.post("/admin/collections", collections::store);
        route.get("/admin/collections/{name}", collections::show);
        route.patch("/admin/collections/{name}", collections::update);
        route.delete("/admin/collections/{name}", collections::destroy);
        route.post("/admin/collections/{name}/fields", collections::add_field);
        route.put("/admin/collections/{name}/fields-order", collections::reorder_fields);
        route.patch("/admin/collections/{name}/fields/{field}", collections::update_field);
        route.post(
            "/admin/collections/{name}/fields/{field}/rename",
            collections::rename_field,
        );
        route.delete("/admin/collections/{name}/fields/{field}", collections::delete_field);
        route.get("/admin/files", files::index);
        route
            .post("/admin/files", files::store)
            .middleware(LimitUploads::megabytes(majan_core::settings::UPLOAD_LIMIT_MB as usize));
        // Resumable uploads (tus); larger files than the single-request route takes.
        route.post("/admin/uploads", uploads::create);
        route.get("/admin/uploads/{id}", uploads::show);
        route
            .patch("/admin/uploads/{id}", uploads::patch)
            .middleware(LimitBody::bytes(majan_core::resumable::MAX_CHUNK_BYTES as usize))
            .middleware(Timeout::after(300.seconds()));
        route.delete("/admin/uploads/{id}", uploads::destroy);
        route
            .post("/admin/files/{id}/replace", files::replace)
            .middleware(LimitUploads::megabytes(majan_core::settings::UPLOAD_LIMIT_MB as usize));
        route.get("/admin/files/{id}", files::show);
        route.patch("/admin/files/{id}", files::update);
        route.delete("/admin/files/{id}", files::destroy);
        route.post("/admin/insights/query", insights::query);
        route.get("/admin/endpoints", endpoints::index);
        route.put("/admin/endpoints/{key}", endpoints::save);
        route.delete("/admin/endpoints/{key}", endpoints::destroy);
        route.get("/admin/api-keys", endpoints::keys);
        route.post("/admin/api-keys", endpoints::create_key);
        route.delete("/admin/api-keys/{id}", endpoints::revoke_key);
        route
            .get("/admin/realtime", realtime::admin)
            .middleware(Throttle::per_minute(30).bucket("realtime"));
        route.get("/admin/tenants", tenants::index);
        route.post("/admin/tenants", tenants::store);
        route.patch("/admin/tenants/{id}", tenants::update);
        route.post("/admin/tenants/{id}/adopt", tenants::adopt);
        route.put("/admin/tenants/{id}/branding", tenants::branding);
        route.put("/admin/tenants/{id}/domain", tenants::domain);
        route.post("/admin/tenants/{id}/logo", tenants::logo_store);
        route.delete("/admin/tenants/{id}/logo", tenants::logo_destroy);
        route.get("/admin/branding", tenants::current);
        route.get("/admin/notifications", notifications::index);
        route.post("/admin/notifications/read", notifications::read);
        route.get("/admin/flows", flows::index);
        route.get("/admin/flows/runs/{id}", flows::run_show);
        route.post("/admin/flows/runs/{id}/approve", flows::approve);
        route.post("/admin/flows/runs/{id}/retry", flows::retry);
        route.get("/admin/flows/{key}", flows::show);
        route.put("/admin/flows/{key}", flows::save);
        route.delete("/admin/flows/{key}", flows::destroy);
        route.post("/admin/flows/{key}/run", flows::run);
        route.get("/admin/flows/{key}/runs", flows::runs);
        route.get("/admin/plugins", plugins::index);
        route.get("/admin/plugins/{id}", plugins::show);
        // A manifest may hold 1.5 MiB of source (operations and panel), more once JSON-escaped.
        route
            .put("/admin/plugins/{id}", plugins::save)
            .middleware(LimitBody::megabytes(PLUGIN_BODY_MB));
        route.patch("/admin/plugins/{id}", plugins::update);
        route.delete("/admin/plugins/{id}", plugins::destroy);
        route.post("/admin/plugins/{id}/operations/{op}/run", plugins::run);
        route.get("/admin/extensions", panel_extensions::index);
        // Index, signature and artifact fetches take up to 10 s each.
        route
            .get("/admin/marketplace", marketplace::index)
            .middleware(Timeout::after(60.seconds()));
        route
            .get("/admin/marketplace/{id}/{version}", marketplace::show)
            .middleware(Timeout::after(60.seconds()));
        route
            .post("/admin/marketplace/{id}/{version}/install", marketplace::install)
            .middleware(Timeout::after(60.seconds()));
        route.get("/admin/templates", plugins::templates_index);
        route.get("/admin/templates/export", plugins::templates_export);
        route
            .post("/admin/templates/preview", plugins::templates_preview_body)
            .middleware(LimitBody::megabytes(TEMPLATE_BODY_MB));
        route
            .post("/admin/templates/apply", plugins::templates_apply_body)
            .middleware(LimitBody::megabytes(TEMPLATE_BODY_MB));
        route.get("/admin/templates/{id}", plugins::templates_show);
        route.post("/admin/templates/{id}/preview", plugins::templates_preview);
        route.post("/admin/templates/{id}/apply", plugins::templates_apply);
        route.get("/admin/access", access::index);
        route.put("/admin/access/policies/{key}", access::save_policy);
        route.delete("/admin/access/policies/{key}", access::delete_policy);
        route.put("/admin/access/roles", access::save_role);
        route.delete("/admin/access/roles/{scope}/{name}", access::delete_role);
        route.get("/admin/users/roles", users::roles);
        route.get("/admin/activity", activity::index);
        route.get("/admin/users/{kind}", users::index);
        route.post("/admin/users/{kind}", users::store);
        route.patch("/admin/users/{kind}/{id}", users::update);
        route.delete("/admin/users/{kind}/{id}", users::destroy);
        route.get("/admin/users/app/{id}/export", users::export);
        route.post("/admin/users/app/{id}/forget", users::forget);
        route.get("/admin/dashboards/{key}", insights::show);
        route.put("/admin/dashboards/{key}", insights::save);
        route.get("/admin/items/{collection}/export", transfer::export);
        route.get("/admin/items/{collection}/translations", translations::summary);
        route.get("/admin/items/{collection}/translations/export", translations::export);
        route
            .post("/admin/items/{collection}/translations/import", translations::import)
            .middleware(LimitUploads::megabytes(10));
        route
            .post("/admin/items/{collection}/import", transfer::import)
            .middleware(LimitUploads::megabytes(10));
        route
            .post("/admin/graphql", graphql::admin)
            .middleware(Throttle::per_minute(300).bucket("admin-graphql"));
        route.get("/admin/graphql/schema", graphql::admin_schema);
        route.get("/admin/items/{collection}", items::admin_index);
        route.post("/admin/items/{collection}", items::admin_store);
        route.patch("/admin/items/{collection}", items::admin_update_many);
        route.delete("/admin/items/{collection}", items::admin_destroy_many);
        route.get("/admin/items/{collection}/aggregate", items::admin_aggregate);
        route.post("/admin/items/{collection}/reorder", items::admin_reorder);
        route.get("/admin/items/{collection}/{id}", items::admin_show);
        route.patch("/admin/items/{collection}/{id}", items::admin_update);
        route.delete("/admin/items/{collection}/{id}", items::admin_destroy);
        route.get("/admin/settings", settings::show);
        route.put("/admin/settings", settings::update);
        route.post("/admin/settings/mail-test", settings::mail_test).middleware(Throttle::per_minute(5).bucket("mail-test"));
        route.get("/admin/auth/identities", admin_auth::identities);
        route.post("/admin/auth/link/{provider}", admin_auth::link).middleware(Throttle::per_minute(10).bucket("admin-sso"));
        route.delete("/admin/auth/identities/{id}", admin_auth::unlink);
        route.get("/admin/mcp/consent/{id}", mcp_oauth::consent);
        route.post("/admin/mcp/consent/{id}", mcp_oauth::decide).middleware(Throttle::per_minute(20).bucket("mcp-consent"));
        route.get("/admin/mcp/connections", mcp_oauth::connections);
        route.get("/admin/oidc/clients", oidc::clients);
        route.post("/admin/oidc/clients", oidc::create_client);
        route.delete("/admin/oidc/clients/{id}", oidc::delete_client);
        route.delete("/admin/mcp/connections/{id}", mcp_oauth::disconnect);
        route.get("/admin/backups", settings::backups);
        route.get("/admin/logs", logs::index);
        route.get("/admin/logs/summary", logs::summary);
        route.get("/admin/schema/snapshot", schema::snapshot);
        route.get("/admin/types.ts", schema::types);
        route.post("/admin/schema/diff", schema::diff).middleware(LimitUploads::megabytes(10));
        route.post("/admin/schema/apply", schema::apply).middleware(LimitUploads::megabytes(10));
        route.get("/admin/schema/adopt", schema::adopt_schemas);
        route.post("/admin/schema/adopt/preview", schema::adopt_preview);
        route.post("/admin/schema/adopt", schema::adopt);
        // pg_dump and the off-site copy run inside the request (the default timeout is 30 s).
        route
            .post("/admin/backups", settings::backup_now)
            .middleware(Throttle::per_minute(2).bucket("backup-now"))
            .middleware(Timeout::after(600.seconds()));
        // Database branches: pg_dump and pg_restore run inside the request.
        route.get("/admin/branches", branches::index);
        route
            .post("/admin/branches", branches::create)
            .middleware(Throttle::per_minute(2).bucket("branch-create"))
            .middleware(Timeout::after(600.seconds()));
        route.post("/admin/branches/{name}/diff", branches::diff);
        route.post("/admin/branches/{name}/promote", branches::promote);
        route.delete("/admin/branches/{name}", branches::destroy);
        route.get("/admin/panels", panels::index);
        route.get("/admin/panels/{key}", panels::show);
        route.put("/admin/panels/{key}", panels::save);
        route.delete("/admin/panels/{key}", panels::destroy);
        route.get("/admin/bookmarks", bookmarks::index);
        route.post("/admin/bookmarks", bookmarks::store);
        route.patch("/admin/bookmarks/{id}", bookmarks::update);
        route.delete("/admin/bookmarks/{id}", bookmarks::destroy);
        route.get("/admin/items/{collection}/{id}/revisions", items::admin_revisions);
        route.get("/admin/items/{collection}/{id}/workflow", items::admin_workflow);
        route.get("/admin/items/{collection}/{id}/revisions/{rev}", items::admin_revision);
        route.post("/admin/items/{collection}/{id}/revisions/{rev}/revert", items::admin_revert);
        route.get("/admin/items/{collection}/{id}/versions", items::admin_versions);
        route.post("/admin/items/{collection}/{id}/versions", items::admin_version_store);
        route.get("/admin/items/{collection}/{id}/versions/{key}", items::admin_version);
        route.patch("/admin/items/{collection}/{id}/versions/{key}", items::admin_version_update);
        route.delete("/admin/items/{collection}/{id}/versions/{key}", items::admin_version_destroy);
        route.post("/admin/items/{collection}/{id}/versions/{key}/promote", items::admin_version_promote);
        route.post("/admin/items/{collection}/{id}/preview", items::admin_preview);
        route.get("/admin/items/{collection}/{id}/shares", items::admin_shares);
        route
            .post("/admin/items/{collection}/{id}/shares", items::admin_share_store)
            .middleware(Throttle::per_minute(30).bucket("shares"));
        route.delete("/admin/shares/{id}", items::admin_share_revoke);
        route.get("/admin/items/{collection}/{id}/comments", items::admin_comments);
        route
            .post("/admin/items/{collection}/{id}/comments", items::admin_comment_store)
            .middleware(Throttle::per_minute(30).bucket("comments"));
        route.patch("/admin/items/{collection}/{id}/comments/{comment}", items::admin_comment_update);
        route.delete("/admin/items/{collection}/{id}/comments/{comment}", items::admin_comment_destroy);
        route
            .get("/admin/items/{collection}/{id}/mentionable", items::admin_mentionable)
            .middleware(Throttle::per_minute(60).bucket("mentionable"));
        // Heartbeats every 20 seconds, from several tabs.
        route
            .post("/admin/items/{collection}/{id}/presence", items::admin_presence)
            .middleware(Throttle::per_minute(120).bucket("presence"));
        route
            .delete("/admin/items/{collection}/{id}/presence", items::admin_presence_leave)
            .middleware(Throttle::per_minute(120).bucket("presence"));
        // The assistant calls Claude: its own small budget.
        let assistant_rate = std::env::var("MAJAN_ASSISTANT_PER_MINUTE")
            .ok()
            .and_then(|v| v.trim().parse::<u32>().ok())
            .filter(|n| *n > 0)
            .unwrap_or(10);
        route
            .post("/admin/assistant", assistant::ask)
            .middleware(Throttle::per_minute(assistant_rate).bucket("assistant"))
            // Several model calls, capped at 4 minutes by the service.
            .middleware(Timeout::after(260.seconds()));
        route
            .post("/admin/assistant/plans/{plan}/apply", assistant::apply)
            .middleware(Throttle::per_minute(20).bucket("assistant_apply"));
        route.delete("/admin/assistant/plans/{plan}", assistant::discard);
        route
            .post("/admin/assistant/translate", assistant::translate)
            .middleware(Throttle::per_minute(assistant_rate).bucket("assistant"))
            .middleware(Timeout::after(150.seconds()));
        route
            .post("/admin/assistant/describe", assistant::describe)
            .middleware(Throttle::per_minute(assistant_rate).bucket("assistant"))
            .middleware(Timeout::after(150.seconds()));
    });

    // Application
    route.get("/auth/oauth/providers", oauth::providers);
    route
        .post("/auth/oauth/{provider}/start", oauth::start)
        .middleware(Throttle::per_minute(20).bucket("oauth-start"));
    route
        .get("/auth/oauth/{provider}/callback", oauth::callback)
        .middleware(Throttle::per_minute(30).bucket("oauth-callback"));
    route
        .post("/auth/oauth/exchange", oauth::exchange)
        .middleware(Throttle::per_minute(20).bucket("oauth-exchange"));
    route
        .post("/auth/passkeys/login/options", passkeys::login_options)
        .middleware(Throttle::per_minute(30).bucket("passkey-options"));
    route
        .post("/auth/passkeys/login", passkeys::login)
        .middleware(Throttle::per_minute(20).bucket("passkey-login"));
    route
        .post("/auth/login", app_auth::login)
        .middleware(Throttle::per_minute(10).bucket("app-login"));
    // Live preview: the token in `X-Majan-Preview` names one item.
    route
        .get("/preview", items::preview_show)
        .middleware(Throttle::per_minute(240).bucket("preview"));
    // Tenant logos for the sign-in page.
    route
        .get("/branding/logo/{key}", tenants::logo_show)
        .middleware(Throttle::per_minute(600).bucket("branding"));
    // Panel extension frames: public (an iframe sends no token), sandboxed by their CSP.
    route
        .get("/extensions/{plugin}/{kind}/{name}", panel_extensions::frame)
        .middleware(Throttle::per_minute(600).bucket("extensions"));
    // Share links: the token in `X-Majan-Share` names one item.
    route
        .get("/shared", items::shared_show)
        .middleware(Throttle::per_minute(120).bucket("shared"));
    // Custom endpoints: auth, rate limits and caching are per endpoint.
    route
        .any("/x/{*path}", endpoints::dispatch)
        .middleware(Throttle::per_minute(1200).bucket("custom-endpoints"));
    route
        .post("/flows/hooks/{key}", flows::webhook)
        .middleware(Throttle::per_minute(120).bucket("webhooks"));
    route
        .post("/flows/hooks/{tenant}/{key}", flows::tenant_webhook)
        .middleware(Throttle::per_minute(120).bucket("webhooks"));
    // Email sign-up and sign-in; each address also has its own limit.
    route
        .post("/auth/register", email_auth::register)
        .middleware(Throttle::per_minute(5).bucket("email-register"));
    route
        .post("/auth/email/verify", email_auth::verify)
        .middleware(Throttle::per_minute(10).bucket("email-verify"));
    route
        .post("/auth/password/forgot", email_auth::forgot)
        .middleware(Throttle::per_minute(5).bucket("password-forgot"));
    route
        .post("/auth/password/reset", email_auth::reset)
        .middleware(Throttle::per_minute(10).bucket("password-reset"));
    route
        .post("/auth/email-code/send", email_auth::send_code)
        .middleware(Throttle::per_minute(5).bucket("email-code-send"));
    route
        .post("/auth/email-code/verify", email_auth::verify_code)
        .middleware(Throttle::per_minute(10).bucket("email-code-verify"));
    route
        .post("/auth/otp/send", app_auth::otp_send)
        .middleware(Throttle::per_minute(5).bucket("otp-send"));
    route
        .post("/auth/otp/verify", app_auth::otp_verify)
        .middleware(Throttle::per_minute(10).bucket("otp-verify"));
    route.middleware(Authenticate::via::<AppTokens>()).group(|route| {
        route.get("/auth/me", app_auth::me);
        // Sign-in for other apps: the person approves in the app panel.
        route
            .post("/oidc/requests/{id}", oidc::decide)
            .middleware(Throttle::per_minute(20).bucket("oidc-consent"));
        route
            .post("/auth/passkeys/register/options", passkeys::register_options)
            .middleware(Throttle::per_minute(20).bucket("passkey-register"));
        route
            .post("/auth/passkeys/register", passkeys::register)
            .middleware(Throttle::per_minute(20).bucket("passkey-register"));
        route.get("/auth/passkeys", passkeys::index);
        route.delete("/auth/passkeys/{id}", passkeys::destroy);
        route.get("/files/{id}", files::app_show);
        // The app panel: definition, widget data and the file library.
        route.get("/panel", panels::mine);
        route.get("/panel/{key}", panels::open);
        route.get("/panel/{key}/collections", panels::collections);
        route.get("/panel/{key}/interfaces", panels::interfaces);
        route
            .get("/panel/{key}/widgets/{dashboard}/{widget}", panels::widget)
            .middleware(Throttle::per_minute(600).bucket("panel-widgets"));
        route.get("/panel/{key}/files", panels::files_index);
        route
            .post("/panel/{key}/files", panels::files_store)
            .middleware(LimitUploads::megabytes(50));
    });
    // Signed in or anonymous (`public` role); policies decide what is visible.
    // Image variants for <img> tags: public files, or private ones with a signed URL.
    route
        .get("/assets/{id}", assets::show)
        .middleware(Throttle::per_minute(600).bucket("assets"));
    route
        .get("/realtime", realtime::app)
        .middleware(Throttle::per_minute(30).bucket("realtime"));
    // MCP server for AI clients: API keys with MCP turned on.
    route
        .post("/mcp", mcp::post)
        .middleware(Throttle::per_minute(240).bucket("mcp"));
    route.get("/mcp", mcp::not_allowed);
    route.delete("/mcp", mcp::not_allowed);
    // OAuth 2.1 for MCP clients; the admin consents in the panel.
    route
        .post("/mcp/oauth/register", mcp_oauth::register)
        .middleware(Throttle::per_minute(10).bucket("mcp-register"));
    route
        .get("/mcp/oauth/authorize", mcp_oauth::authorize)
        .middleware(Throttle::per_minute(30).bucket("mcp-authorize"));
    route
        .post("/mcp/oauth/token", mcp_oauth::token)
        .middleware(Throttle::per_minute(60).bucket("mcp-token"));
    route
        .post("/mcp/oauth/revoke", mcp_oauth::revoke)
        .middleware(Throttle::per_minute(60).bucket("mcp-token"));
    // OpenID Connect provider for other apps (off by default).
    route
        .get("/oidc/authorize", oidc::authorize)
        .middleware(Throttle::per_minute(60).bucket("oidc-authorize"));
    route
        .post("/oidc/token", oidc::token)
        .middleware(Throttle::per_minute(120).bucket("oidc-token"));
    route
        .get("/oidc/userinfo", oidc::userinfo)
        .middleware(Throttle::per_minute(600).bucket("oidc-userinfo"));
    route
        .post("/oidc/userinfo", oidc::userinfo)
        .middleware(Throttle::per_minute(600).bucket("oidc-userinfo"));
    route
        .get("/oidc/jwks", oidc::jwks)
        .middleware(Throttle::per_minute(600).bucket("oidc-jwks"));
    route
        .get("/oidc/requests/{id}", oidc::request_info)
        .middleware(Throttle::per_minute(60).bucket("oidc-consent-info"));
    route
        .post("/graphql", graphql::app)
        .middleware(Throttle::per_minute(300).bucket("graphql"));
    route.get("/items/{collection}", items::app_index);
    route.post("/items/{collection}", items::app_store);
    route.patch("/items/{collection}", items::app_update_many);
    route.delete("/items/{collection}", items::app_destroy_many);
    route.get("/items/{collection}/aggregate", items::app_aggregate);
    route.post("/items/{collection}/reorder", items::app_reorder);
    route.get("/items/{collection}/{id}", items::app_show);
    route.patch("/items/{collection}/{id}", items::app_update);
    route.delete("/items/{collection}/{id}", items::app_destroy);
    route.get("/items/{collection}/{id}/workflow", items::app_workflow);
}
