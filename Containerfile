# Lumenark Hub container image (M6 slice 4, OQ-15; design §5).
#
# Multi-stage: pinned Rust builder, pinned Fedora runtime (owner preference;
# debian:bookworm-slim is the documented fallback — see docs/deployment.md).
# The bookworm-built binary runs on Fedora's newer glibc (glibc is
# backward-compatible). Build: podman build -t lumenark-hub .

# --- Builder ---------------------------------------------------------------
# rust:1-bookworm satisfies the workspace rust-version = "1.85".
FROM docker.io/library/rust:1-bookworm AS builder
WORKDIR /build
COPY . .
# --locked: Cargo.lock is committed and is the resolved truth (M6 slice 3
# makes NOTICE generation depend on it, so it must stay authoritative).
RUN cargo build --release --locked -p lumenark-hub-app

# --- Runtime ---------------------------------------------------------------
FROM docker.io/library/fedora:42
# ca-certificates: TLS trust roots for any outbound HTTPS.
# curl-minimal: container healthchecks and operator debugging.
RUN dnf install -y ca-certificates curl-minimal && dnf clean all \
    && useradd --system --no-create-home --shell /usr/sbin/nologin hub \
    && mkdir -p /data /usr/share/doc/lumenark-hub \
    && chown hub:hub /data
COPY --from=builder /build/target/release/lumenark-hub-app /usr/local/bin/lumenark-hub
COPY NOTICE /usr/share/doc/lumenark-hub/NOTICE
# Non-root runtime (platform spec hardening). /data is owned by hub so a
# named volume mounted there initializes with hub ownership (volume copy-up).
USER hub
VOLUME ["/data"]
EXPOSE 8080
# Configuration is environment-only (see docs/deployment.md):
#   HUB_DATABASE_URL (required), HUB_BIND_ADDR, HUB_DATA_DIR=/data, ...
ENV HUB_DATA_DIR=/data
ENTRYPOINT ["/usr/local/bin/lumenark-hub"]
