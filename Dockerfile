# OpenBizStock — self-hosted single Rust binary, single SQLite file.
# The runtime image contains only the binary: no language runtime.

# ---- build stage -----------------------------------------------------------
FROM rust:1-slim AS builder

WORKDIR /build

COPY . .
RUN --mount=type=cache,target=/usr/local/cargo/registry \
    --mount=type=cache,target=/build/target \
    cargo build --release -p stock-server \
    && cp target/release/openbizstock /openbizstock

# ---- runtime stage ---------------------------------------------------------
FROM debian:bookworm-slim

ENV PORT=8787 \
    OBS_DB=/data/openbizstock.db

COPY --from=builder /openbizstock /usr/local/bin/openbizstock

# Non-root user; the SQLite database (and its WAL) live on the /data volume.
RUN useradd --system --uid 10001 --home-dir /data --shell /usr/sbin/nologin openbizstock \
    && mkdir -p /data \
    && chown openbizstock:openbizstock /data
VOLUME ["/data"]

USER openbizstock
EXPOSE 8787

# The slim runtime has no curl/wget, so probe /health over bash's /dev/tcp.
HEALTHCHECK --interval=30s --timeout=5s --start-period=10s --retries=3 \
  CMD bash -c 'exec 3<>"/dev/tcp/127.0.0.1/${PORT:-8787}"; printf "GET /health HTTP/1.0\r\nHost: localhost\r\n\r\n" >&3; head -n 1 <&3 | grep -q " 200 "'

# Subcommands: serve (default) | mcp | seed — e.g. `docker run <image> seed`.
ENTRYPOINT ["openbizstock"]
CMD ["serve"]
