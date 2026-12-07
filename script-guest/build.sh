#!/usr/bin/env bash
# Rebuilds the JavaScript sandbox runtime used by the flow `script` step and
# copies it to apps/server/wasm/script.wasm (committed, so server builds need
# no WASM toolchain). Run from anywhere; needs Docker.
set -euo pipefail
root="$(cd "$(dirname "$0")/.." && pwd)"
docker run --rm -v "$root":/app -w /app/script-guest \
  -v majan-cargo-registry:/usr/local/cargo/registry -v majan-guest-target:/app/script-guest/target \
  rust:1.100 sh -c 'rustup target add wasm32-wasip1 >/dev/null 2>&1 \
    && cargo build --release --locked --target wasm32-wasip1 \
    && cp target/wasm32-wasip1/release/majan_script_guest.wasm /app/apps/server/wasm/script.wasm'
shasum -a 256 "$root/apps/server/wasm/script.wasm"
