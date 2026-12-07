# Contributing

1. Business rules go in `crates/majan-core` (no framework imports there). HTTP and storage adapters go in `apps/server`.
2. Every core change needs unit tests: `cargo test -p majan-core`.
3. Code comments are written in English. Translations live in `admin/src/i18n/locales`.
4. Run before opening a PR:
   - `cargo fmt --all && cargo clippy --all-targets -- -D warnings`
   - `npm --prefix admin run build`
5. Security-sensitive changes (SQL compilation, auth, permissions, storage) need a test that proves the attack fails.
