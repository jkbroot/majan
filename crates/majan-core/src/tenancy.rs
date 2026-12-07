//! Tenancy strategies, chosen once at install time.
//!
//! | Mode              | Isolation                                      | Good for                      |
//! |-------------------|------------------------------------------------|-------------------------------|
//! | `single`          | none needed                                    | one product, one customer     |
//! | `shared_database` | `tenant_id` column + PostgreSQL Row-Level Security | many small tenants (SaaS)  |
//! | `schema_per_tenant` | one PostgreSQL schema per tenant (`search_path`) | stronger isolation, per-tenant backup |
//!
//! The rest of the system only depends on [`TenantContext`]; switching strategy
//! is a configuration change, not a code change (Liskov: every strategy honours
//! the same contract).

use serde::{Deserialize, Serialize};

use crate::error::{CoreError, CoreResult};
use crate::filter::{Filter, Op};
use crate::ident::Ident;
use crate::permission::AccessScope;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum TenancyMode {
    #[default]
    Single,
    SharedDatabase,
    SchemaPerTenant,
}

/// How the tenant is identified on each request.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum TenantResolution {
    /// `acme.example.com` → tenant `acme`
    #[default]
    Subdomain,
    /// `X-Tenant: acme`
    Header,
    /// Path prefix `/t/acme/...`
    Path,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Tenant {
    pub id: i64,
    pub slug: String,
}

/// The tenant a request runs as. Built by middleware, read by repositories.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TenantContext {
    /// Single-tenant install, or a platform-level request.
    None,
    Tenant(Tenant),
}

impl TenantContext {
    /// Extra row filter for `shared_database`. Applied in addition to RLS
    /// (two independent layers: if one is misconfigured the other still holds).
    pub fn row_filter(&self, mode: TenancyMode) -> Option<Filter> {
        match (mode, self) {
            // Schema-per-tenant tables keep `tenant_id` too: a third layer.
            (
                TenancyMode::SharedDatabase | TenancyMode::SchemaPerTenant,
                TenantContext::Tenant(t),
            ) => Some(Filter::Cond {
                field: "tenant_id".into(),
                op: Op::Eq,
                value: t.id.into(),
            }),
            _ => None,
        }
    }

    /// PostgreSQL schema for `schema_per_tenant`.
    pub fn schema(&self, mode: TenancyMode) -> CoreResult<Option<Ident>> {
        match (mode, self) {
            (TenancyMode::SchemaPerTenant, TenantContext::Tenant(t)) => {
                Ok(Some(Ident::parse(&schema_name(t.id))?))
            }
            (TenancyMode::SchemaPerTenant, TenantContext::None) => Err(CoreError::InvalidConfig(
                "this request needs a tenant".into(),
            )),
            _ => Ok(None),
        }
    }
}

/// Schema holding a tenant's collection tables in `schema_per_tenant`
/// installs. Built from the numeric id, so it is a safe identifier and does
/// not change when the tenant's slug does.
pub fn schema_name(tenant_id: i64) -> String {
    format!("majan_tenant_{tenant_id}")
}

/// The application-level tenant layer (PostgreSQL RLS is the second, independent
/// layer): every read and write is limited to `tenant_id`, and inserts always
/// get the tenant, whatever the payload says.
pub fn scope_for_tenant(mut scope: AccessScope, tenant_id: i64) -> AccessScope {
    let cond = Filter::Cond {
        field: "tenant_id".into(),
        op: Op::Eq,
        value: tenant_id.into(),
    };
    scope.row_filter = Some(match scope.row_filter.take() {
        Some(f) => Filter::And(vec![f, cond]),
        None => cond,
    });
    scope.presets.insert("tenant_id".into(), tenant_id.into());
    scope
}

/// Extracts the tenant slug from request parts. Pure, so it is unit-testable;
/// the HTTP middleware just feeds it the host, header and path.
pub fn resolve_slug<'a>(
    how: TenantResolution,
    host: Option<&'a str>,
    header: Option<&'a str>,
    path: &'a str,
    base_domain: &str,
) -> Option<&'a str> {
    let slug = match how {
        TenantResolution::Subdomain => host?
            .split(':')
            .next()?
            .strip_suffix(base_domain)?
            .strip_suffix('.')?,
        TenantResolution::Header => header?,
        TenantResolution::Path => path.strip_prefix("/t/")?.split('/').next()?,
    };
    let valid = !slug.is_empty()
        && slug.len() <= 40
        && slug
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-');
    valid.then_some(slug)
}

/// The host of a URL such as `APP_URL`, without scheme, port or path.
pub fn host_of_url(url: &str) -> &str {
    let authority = url.split_once("://").map_or(url, |(_, rest)| rest);
    let authority = authority.split(['/', '?', '#']).next().unwrap_or_default();
    let authority = authority.rsplit_once('@').map_or(authority, |(_, h)| h);
    match authority.strip_prefix('[') {
        Some(rest) => rest.split_once(']').map_or(authority, |(ip, _)| &authority[..ip.len() + 2]),
        None => authority.split(':').next().unwrap_or_default(),
    }
}

/// Whether `host` is `parent` or one of its subdomains (case-insensitive;
/// no ports). `evilexample.com` is not under `example.com`.
pub fn is_under(host: &str, parent: &str) -> bool {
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

/// Checks a tenant's custom domain and returns it lowercased. A plain
/// hostname with at least one dot: no scheme, port, path, wildcard or IP
/// address, and never the install's own host (`APP_URL`) or base domain or
/// anything under them, which would let a tenant take over other tenants'
/// addresses.
pub fn normalize_domain(raw: &str, app_host: &str, base_domain: &str) -> Result<String, &'static str> {
    let bad = |m: &'static str| m;
    let d = raw.trim().trim_end_matches('.').to_ascii_lowercase();
    if d.is_empty() || d.len() > 253 {
        return Err(bad("the domain needs 1-253 characters"));
    }
    let labels: Vec<&str> = d.split('.').collect();
    if labels.len() < 2 {
        return Err(bad(
            "the domain needs at least one dot, like portal.example.com",
        ));
    }
    for l in &labels {
        let ok = (1..=63).contains(&l.len())
            && l.bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
            && !l.starts_with('-')
            && !l.ends_with('-');
        if !ok {
            return Err(bad(
                "each part of the domain needs 1-63 letters, digits or dashes (punycode for other scripts)",
            ));
        }
    }
    if labels
        .last()
        .is_some_and(|tld| tld.bytes().all(|b| b.is_ascii_digit()))
    {
        return Err(bad("an IP address is not a domain"));
    }
    if d == "localhost" || d.ends_with(".localhost") {
        return Err(bad("localhost cannot be a tenant domain"));
    }
    if is_under(&d, app_host) || is_under(&d, base_domain) {
        return Err(bad(
            "the domain must not be the install's own address or under it",
        ));
    }
    Ok(d)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolves_subdomains_safely() {
        let r = |h| {
            resolve_slug(
                TenantResolution::Subdomain,
                Some(h),
                None,
                "/",
                "example.com",
            )
        };
        assert_eq!(r("acme.example.com"), Some("acme"));
        assert_eq!(r("acme.example.com:8080"), Some("acme"));
        assert_eq!(r("example.com"), None);
        assert_eq!(r("ev'il.example.com"), None);
        assert_eq!(r("acme.attacker.com"), None);
    }

    #[test]
    fn shared_database_adds_tenant_filter() {
        let ctx = TenantContext::Tenant(Tenant {
            id: 3,
            slug: "acme".into(),
        });
        assert!(ctx.row_filter(TenancyMode::SharedDatabase).is_some());
        assert!(ctx.row_filter(TenancyMode::Single).is_none());
        assert_eq!(
            ctx.schema(TenancyMode::SchemaPerTenant)
                .unwrap()
                .unwrap()
                .as_str(),
            "majan_tenant_3"
        );
        assert!(ctx.row_filter(TenancyMode::SchemaPerTenant).is_some());
    }

    #[test]
    fn tenant_scope_adds_filter_and_preset() {
        let base = AccessScope {
            row_filter: Some(Filter::Cond {
                field: "status".into(),
                op: Op::Eq,
                value: "published".into(),
            }),
            ..Default::default()
        };
        let s = scope_for_tenant(base, 7);
        assert_eq!(s.presets["tenant_id"], 7);
        match s.row_filter {
            Some(Filter::And(parts)) => assert_eq!(parts.len(), 2),
            other => panic!("unexpected {other:?}"),
        }
        let s = scope_for_tenant(AccessScope::full(), 3);
        assert!(matches!(s.row_filter, Some(Filter::Cond { .. })));
    }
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

    #[test]
    fn custom_domains_are_strict() {
        let n = |d| normalize_domain(d, "majan.example.com", "example.com");
        assert_eq!(n(" Portal.Acme.COM. ").unwrap(), "portal.acme.com");
        assert_eq!(n("xn--mgbh0fb.sa").unwrap(), "xn--mgbh0fb.sa");
        for bad in [
            "acme",
            "",
            "https://acme.com",
            "acme.com:8443",
            "acme.com/x",
            "*.acme.com",
            "a_b.com",
            "-a.com",
            "a-.com",
            "10.0.0.1",
            "localhost",
            "x.localhost",
            "example.com",
            "shop.example.com",
            "majan.example.com",
            "متجر.com",
            "a..com",
        ] {
            assert!(n(bad).is_err(), "{bad}");
        }
        assert!(n(&format!("{}.com", "a".repeat(64))).is_err());
        assert!(normalize_domain("acme.com", "", "").is_ok());
    }
}
