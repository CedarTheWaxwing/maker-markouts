# Multi stage image: Rust API + Vite web + baked SQLite snapshot.
# Build context must include data/flint.db (see scripts/prepare-deploy.ps1).

FROM rust:1-bookworm AS rust-builder
WORKDIR /build/indexer
COPY indexer/Cargo.toml indexer/Cargo.lock ./
COPY indexer/src ./src
COPY indexer/migrations ./migrations
COPY indexer/tests ./tests
RUN cargo build --release --bin flint-api

FROM node:22-bookworm AS web-builder
WORKDIR /web
COPY web/package.json web/package-lock.json ./
RUN npm ci
COPY web/ ./
RUN npm run build

FROM debian:bookworm-slim
RUN apt-get update \
    && apt-get install -y --no-install-recommends ca-certificates \
    && rm -rf /var/lib/apt/lists/*
WORKDIR /app
COPY --from=rust-builder /build/indexer/target/release/flint-api /app/flint-api
COPY --from=web-builder /web/dist /app/web
COPY data/flint.db /app/data/flint.db
RUN chown -R nobody:nogroup /app

ENV HOST=0.0.0.0
ENV PORT=8080
ENV DATABASE_URL=sqlite:///app/data/flint.db
ENV WEB_DIST=/app/web
# LIVE=1 turns on Flint SubscribeFills; leave off for scale to zero demos.

EXPOSE 8080
USER nobody
CMD ["/app/flint-api"]
