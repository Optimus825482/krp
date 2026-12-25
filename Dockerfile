# 1) Frontend PWA build
FROM node:24-alpine AS web-builder
WORKDIR /build/web
COPY web/package.json web/package-lock.json* ./
RUN npm ci || npm install
COPY web/ ./
RUN npm run build

# 2) Rust Axum backend build
FROM rust:1-bookworm AS server-builder
WORKDIR /build/server
COPY server/Cargo.toml server/Cargo.lock* ./
COPY server/src ./src
COPY server/migrations ./migrations
COPY server/assets ./assets
RUN cargo build --release

# 3) Minimal runtime
FROM debian:bookworm-slim
RUN apt-get update && apt-get install -y --no-install-recommends ca-certificates libssl3 curl && rm -rf /var/lib/apt/lists/*
WORKDIR /app
COPY --from=server-builder /build/server/target/release/crypto-scanner-server /app/crypto-scanner-server
COPY --from=web-builder /build/web/dist /app/web/dist
EXPOSE 8080
CMD ["/app/crypto-scanner-server"]
