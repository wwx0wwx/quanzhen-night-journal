FROM rust:slim-bookworm AS builder

WORKDIR /build

ENV CARGO_BUILD_JOBS=2

RUN apt-get update && apt-get install -y --no-install-recommends \
    ca-certificates \
    && rm -rf /var/lib/apt/lists/*

COPY backend/Cargo.toml backend/Cargo.lock backend/
COPY backend/src backend/src

# Build release binary with locked dependencies.
RUN cargo build --manifest-path backend/Cargo.toml --locked --release --bin quanzhen-core

FROM debian:bookworm-slim

RUN apt-get update && apt-get install -y --no-install-recommends \
    ca-certificates \
    curl \
    gosu \
    && rm -rf /var/lib/apt/lists/* \
    && groupadd -g 1000 quanzhen \
    && useradd -u 1000 -g quanzhen -m -s /usr/sbin/nologin quanzhen

WORKDIR /app

COPY --from=builder /build/backend/target/release/quanzhen-core /usr/local/bin/quanzhen-core
COPY backend/entrypoint.sh /usr/local/bin/entrypoint.sh
COPY presets /app/presets
COPY doc /app/doc

RUN chmod +x /usr/local/bin/quanzhen-core /usr/local/bin/entrypoint.sh \
    && mkdir -p /app/data /app/hugo/content /app/hugo/public /app/inbox \
    && chown -R quanzhen:quanzhen /app

EXPOSE 8000

ENTRYPOINT ["/usr/local/bin/entrypoint.sh"]
