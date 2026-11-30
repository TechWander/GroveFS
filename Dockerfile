FROM rust:1-slim-bookworm AS builder

WORKDIR /build
RUN apt-get update \
    && apt-get install -y --no-install-recommends build-essential git pkg-config \
    && rm -rf /var/lib/apt/lists/*

COPY Cargo.toml Cargo.lock ./
COPY src ./src
RUN cargo build --release --locked --bin grovefs

FROM debian:bookworm-slim

RUN apt-get update \
    && apt-get install -y --no-install-recommends ca-certificates fuse3 passwd \
    && rm -rf /var/lib/apt/lists/* \
    && groupadd --gid 10001 grovefs \
    && useradd --uid 10001 --gid 10001 --no-create-home --home /data grovefs \
    && mkdir -p /data \
    && chown grovefs:grovefs /data

COPY --from=builder /build/target/release/grovefs /usr/local/bin/grovefs

WORKDIR /data
USER grovefs
VOLUME ["/data"]

EXPOSE 50055 50100 50110 50111 8787

ENTRYPOINT ["grovefs"]
CMD ["--help"]
