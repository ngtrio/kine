# Stage 1: Build static React + TanStack SPA (zero Node dependency at runtime)
FROM node:22-slim AS web-builder
WORKDIR /web
RUN corepack enable
COPY web/package.json web/pnpm-lock.yaml* ./
RUN if [ -f pnpm-lock.yaml ]; then pnpm install --frozen-lockfile; else pnpm install; fi
COPY web/ ./
RUN pnpm build

# Stage 2: Build pure-Rust single binary (rustls + bundled SQLite, matching bookworm glibc)
FROM rust:1-bookworm AS rust-builder
WORKDIR /app
COPY Cargo.toml Cargo.lock* ./
COPY migrations/ ./migrations/
COPY src/ ./src/
RUN cargo build --release --bin kine && strip /app/target/release/kine

# Stage 3: Minimal runtime image
FROM debian:bookworm-slim
RUN apt-get update && apt-get install -y --no-install-recommends ca-certificates tzdata \
    && rm -rf /var/lib/apt/lists/*
WORKDIR /app
COPY --from=rust-builder /app/target/release/kine /app/kine
COPY --from=web-builder /web/dist /app/ui
COPY sites/ /app/builtin-sites/

# Default listen_addr is 127.0.0.1:17620 (override via kine.toml or KINE_LISTEN_ADDR)
ENV KINE_DATA_DIR=/data \
    KINE_UI_DIR=/app/ui \
    KINE_BUILTIN_SITES_DIR=/app/builtin-sites

VOLUME ["/data"]
EXPOSE 17620
ENTRYPOINT ["/app/kine"]
