# syntax=docker/dockerfile:1.7
# ---- build ----
FROM rust:1.100-trixie AS build
WORKDIR /src
COPY . .
RUN --mount=type=cache,target=/usr/local/cargo/registry \
    --mount=type=cache,target=/src/target \
    cargo build --release -p majan-server --bin majan \
 && cp target/release/majan /usr/local/bin/majan

# ---- runtime: small, non-root, no shell tools beyond what is needed ----
FROM debian:trixie-slim AS runtime
RUN apt-get update \
 && apt-get install -y --no-install-recommends ca-certificates curl postgresql-client \
 && rm -rf /var/lib/apt/lists/* \
 && useradd --system --uid 10001 --home /app majan
WORKDIR /app
COPY --from=build /usr/local/bin/majan /usr/local/bin/majan
COPY apps/server/storage ./storage
COPY majan.example.toml ./majan.toml
RUN mkdir -p storage/backups && chown -R majan:majan /app
USER majan
ENV SERVER_HOST=0.0.0.0 \
    SERVER_PORT=8000 \
    APP_ENV=production \
    APP_DEBUG=false
EXPOSE 8000
HEALTHCHECK --interval=10s --timeout=3s --retries=5 CMD curl -fsS http://127.0.0.1:8000/up || exit 1
ENTRYPOINT ["majan"]
