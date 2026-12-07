# Upgrading Laravel for Rust

The framework is pinned exactly (`laravel-rust = "=x.y.z"`) in `apps/server/Cargo.toml`.
Only `apps/server` imports `laravel::`; `crates/majan-core` is unaffected by upgrades.

1. Read the new version's `UPGRADE.md` (shipped inside the crate, also `docs/upgrade.md`).
2. Bump the version in `apps/server/Cargo.toml` and in `docker/server.Dockerfile` if the minimum Rust version changed.
3. `docker run --rm -v "$PWD":/app -w /app rust:<version> cargo check -p majan-server --all-targets`
4. Fix compile errors in `apps/server` only.
5. Run the server tests against Postgres (CI) and the smoke test in `docs/smoke.sh`.
6. `cargo clippy --all-targets -- -D warnings`, then open a PR titled `chore: laravel-rust x.y.z`.
