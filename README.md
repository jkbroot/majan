<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/brand/majan-logo-dark.svg">
    <img src="docs/brand/majan-logo-light.svg" alt="Majan" width="320">
  </picture>
</p>

# Majan

> Formerly **Asas**. Existing installs upgrade in place.

**An open-source (MIT) backend platform**: model your data, get a secure REST API instantly, and manage everything from a bilingual (Arabic/English) panel. Built in Rust on [Laravel for Rust](https://laravel.com/rust), with a React admin.

> Status: **pre-alpha**. Laravel for Rust itself is in beta (0.x). See [docs/PLAN.ar.md](docs/PLAN.ar.md) for the full plan (Arabic).

## Highlights

- **Dynamic collections**: create tables from the panel; CRUD at `/api/v1/items/{collection}`.
- **Safe query compiler**: allowlisted identifiers, parameterised values, capped limits.
- **Access policies**: deny-by-default, field- and row-level rules, policies on roles *and* users, role inheritance, IP/2FA/time guard-rails.
- **Separate identities**: panel admins and application users never share tables, tokens or guards.
- **Translatable fields**: one `jsonb` column per field, locale fallback chain, per-locale filter/sort/search, merge-on-write.
- **Dynamic dashboards**: declarative widgets computed with the viewer's permissions.
- **Flows**: durable, branching, retries, human approvals, versioned runs; steps for data, HTTP, SMS, email, WhatsApp, panel notifications and Claude (AI).
- **Custom APIs**: endpoints defined in the panel with typed input contracts, five auth modes, API keys, rate limits and caching.
- **Storage**: multiple disks (AWS S3, Cloudflare R2, Wasabi, MinIO, …) with public/private rules.
- **Realtime**: server-sent change events for the panel and apps, filtered by each reader's permissions (`GET /api/v1/realtime`).
- **Tenancy**: single or shared database, chosen at install. Shared installs isolate every tenant twice: a `tenant_id` condition in every query and PostgreSQL Row-Level Security (forced, through a non-superuser role); users, files, API keys, realtime and flow runs are per tenant.

## Quick start

```bash
cp .env.example .env              # set APP_KEY and MAJAN_ADMIN_PASSWORD (12+ chars)
cp majan.example.toml majan.toml
docker compose up -d --build
open http://localhost:8080
```

## Layout

| Path | What |
|---|---|
| `crates/majan-core` | Framework-free domain: schema, query compiler, permissions, i18n, flows, endpoints, storage, tenancy |
| `apps/server` | Laravel for Rust application (the only crate that depends on the framework) |
| `admin` | React 19 + TypeScript + Tailwind panel (RTL, light/dark) |
| `docker` | Dockerfiles and the Caddy config |

## Development

```bash
cargo test -p majan-core                       # domain tests (any Rust >= 1.85)
docker compose up -d postgres redis server    # API on 127.0.0.1:8000
npm --prefix admin install && npm --prefix admin run dev   # panel on :5173
```

The server needs Rust 1.99+; the Docker build uses `rust:1.100`.

## SDKs

| Package | Path | What |
|---|---|---|
| `majan/laravel` | [sdks/laravel](sdks/laravel) | Laravel 11–13: Eloquent-like queries, sign users in with JWTs, custom APIs, signed flow triggers |
| `@majan/sdk` | [sdks/js](sdks/js) | TypeScript client for browsers and Node: items, filters, translations, OTP, files, custom APIs, realtime |

## License

MIT. See [LICENSE](LICENSE).
