# syntax=docker/dockerfile:1

# Stage 1: Build static React + TanStack SPA (zero Node dependency at runtime)
FROM node:22-slim AS web-builder
WORKDIR /web
RUN npm install -g pnpm@10
COPY web/package.json web/pnpm-lock.yaml* ./
RUN --mount=type=cache,target=/root/.local/share/pnpm/store \
    if [ -f pnpm-lock.yaml ]; then pnpm install --frozen-lockfile; else pnpm install; fi
COPY web/ ./
RUN pnpm build

# Stage 2: Build pure-Rust single binary (rustls + bundled SQLite, matching bookworm glibc)
FROM rust:1-bookworm AS rust-builder
WORKDIR /app
COPY Cargo.toml Cargo.lock* ./
COPY migrations/ ./migrations/
COPY src/ ./src/
RUN --mount=type=cache,target=/usr/local/cargo/registry \
    --mount=type=cache,target=/usr/local/cargo/git \
    --mount=type=cache,target=/app/target \
    cargo build --release --bin kine && \
    cp /app/target/release/kine /usr/local/bin/kine && \
    strip /usr/local/bin/kine

# Stage 3: Minimal runtime image
FROM debian:bookworm-slim
RUN apt-get update && apt-get install -y --no-install-recommends ca-certificates tzdata \
    && rm -rf /var/lib/apt/lists/*
WORKDIR /app
COPY --from=rust-builder /usr/local/bin/kine /app/kine
COPY --from=web-builder /web/dist /app/ui
COPY sites/ /app/builtin-sites/
RUN chmod -R a+rX /app

# Bind 0.0.0.0 inside container so Docker bridge / Unraid port mappings work out of the box
# (Host exposure is controlled by Docker port publish, e.g. 127.0.0.1:17620:17620)
ENV KINE_LISTEN_ADDR=0.0.0.0:17620 \
    KINE_DATA_DIR=/data \
    KINE_UI_DIR=/app/ui \
    KINE_BUILTIN_SITES_DIR=/app/builtin-sites

VOLUME ["/data"]
EXPOSE 17620
ENTRYPOINT ["/app/kine"]
