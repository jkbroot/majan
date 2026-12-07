# syntax=docker/dockerfile:1.7
FROM node:22-alpine AS build
WORKDIR /app
COPY admin/package.json admin/package-lock.json* ./
# Generous retries: registry downloads can time out on slow or flaky networks.
RUN --mount=type=cache,target=/root/.npm npm ci --no-audit --no-fund --prefer-offline \
      --fetch-retries=6 --fetch-retry-mintimeout=20000 --fetch-retry-maxtimeout=180000 --fetch-timeout=600000
COPY admin/ .
RUN npm run build

FROM caddy:2-alpine
# Unprivileged: the image's caddy binary may bind ports 80 and 443 without
# root (cap_net_bind_service); certificates live in /data.
RUN addgroup -S majan && adduser -S -G majan majan && chown -R majan:majan /data /config
COPY docker/Caddyfile /etc/caddy/Caddyfile
COPY --from=build /app/dist /srv
USER majan
EXPOSE 8080
