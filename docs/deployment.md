# Deployment

Operating Lumenark Hub (platform spec: two deployment modes, TLS required for
non-localhost connections, M6). This document covers the **container** mode
(compose and Quadlet), TLS termination, and the **bare-metal** package
install (.deb/.rpm, M6 slice 5).

State lives in two places — the PostgreSQL database and the data directory
(`renditions/`, `relay/`). Back both up: see [backup-restore.md](backup-restore.md).

## Container quickstart

### Published images (ghcr.io)

Every version tag publishes a ready-built image through the gated release
pipeline (release-automation change): **`ghcr.io/apertune-dev/lumenark-hub:<version>`**,
where `<version>` is the tag without the leading `v` (for example `0.1.1-alpha1`).
Full releases also update `:latest`; pre-release tags (containing `rc`, `beta`,
`alpha`, or `pre`) never do. The image is built from the repository
`Containerfile` on the tagged commit after the project's checks pass, and
carries the generated NOTICE at `/usr/share/doc/lumenark-hub/NOTICE`.

```bash
podman pull ghcr.io/apertune-dev/lumenark-hub:0.1.1-alpha1
# Run it exactly like the locally built image below (same entrypoint, /data
# volume, environment-only configuration):
podman run -d --name lumenark-hub \
  -p 127.0.0.1:8080:8080 \
  -v lumenark-hub-data:/data:Z \
  -e HUB_DATABASE_URL=postgres://hub:hub@host.containers.internal:5432/lumenark_hub \
  -e HUB_REQUIRE_TLS=0 \
  ghcr.io/apertune-dev/lumenark-hub:0.1.1-alpha1
```

### Building from source

```bash
# Build the image (multi-stage: pinned rust:1-bookworm builder, pinned
# fedora:42 runtime, non-root hub user, NOTICE bundled at
# /usr/share/doc/lumenark-hub/NOTICE)
podman build -t localhost/lumenark-hub:latest .

# Recommended: the compose stack (postgres:16 + hub, named volumes,
# healthchecks, hub waits for a healthy db)
podman compose up -d --build
curl http://127.0.0.1:8080/api/v1/health    # ok
curl http://127.0.0.1:8080/api/v1/version   # {"api_version":"1","hub_version":"..."}
podman compose down                          # graceful: SIGTERM drains requests
```

The compose file publishes the hub on **127.0.0.1 only** and sets
`HUB_REQUIRE_TLS=0` — read the [TLS section](#tls-termination) before
changing either. A single container also works if PostgreSQL is reachable
from it (rootless podman reaches the host as `host.containers.internal`):

```bash
podman run -d --name lumenark-hub \
  -p 127.0.0.1:8080:8080 \
  -v lumenark-hub-data:/data:Z \
  -e HUB_DATABASE_URL=postgres://hub:hub@host.containers.internal:5432/lumenark_hub \
  -e HUB_REQUIRE_TLS=0 \
  localhost/lumenark-hub:latest
```

### Base images

- **Builder:** `docker.io/library/rust:1-bookworm` (satisfies the workspace
  `rust-version = "1.85"`), `cargo build --release --locked` — `Cargo.lock`
  is committed and authoritative.
- **Runtime:** `docker.io/library/fedora:42` (owner preference, OQ-15). The
  bookworm-built binary runs on Fedora's newer glibc (glibc is
  backward-compatible). **Fallback:** `debian:bookworm-slim` — change the
  runtime `FROM` line and replace `dnf` with `apt-get`; everything else is
  identical. Pin digests for production fleets.

## Quadlet (systemd user units)

`packaging/quadlet/` mirrors the compose stack as three units:
`lumenark-hub.network`, `lumenark-hub-db.container`,
`lumenark-hub.container`.

```bash
podman build -t localhost/lumenark-hub:latest .
mkdir -p ~/.config/containers/systemd
cp packaging/quadlet/lumenark-hub.* ~/.config/containers/systemd/
systemctl --user daemon-reload
systemctl --user start lumenark-hub.service   # pulls in db + network via Requires/
systemctl --user status lumenark-hub.service
journalctl --user -u lumenark-hub -f          # logs
```

The hub unit `Restart=always`: if the database is not yet accepting
connections the hub exits and systemd restarts it until the db is healthy.
Stops are graceful (SIGTERM drains in-flight requests). The same TLS rules
as compose apply (`PublishPort=127.0.0.1:8080:8080`, `HUB_REQUIRE_TLS=0`).

## TLS termination

A bearer API key is replayable by anyone who intercepts it, so the platform
spec requires TLS for every non-localhost connection. The Hub **does not
terminate TLS itself** (OQ-14): a same-host reverse proxy with automatic
certificates does, and the Hub enforces plain-HTTP refusal itself where it
can see real peer addresses.

**Verified topology facts** (podman 6.2 rootless, M6 slice 4 verification):

- **Bridge networking + published ports hides peer addresses.** Through
  container NAT the Hub sees the gateway IP — even connections to a
  `127.0.0.1`-published port arrive from a non-loopback address. With the
  default `HUB_REQUIRE_TLS=1` every request would get `426 tls_required`.
- **Host networking preserves peer addresses.** With `network_mode: host`
  the Hub sees the real client IP: loopback peers pass, direct remote
  plain-HTTP peers get `426 tls_required` (both verified live).

This gives two supported topologies:

### Topology A — bridge + published port (compose/Quadlet default)

`HUB_REQUIRE_TLS=0` in the container; the port is published on **127.0.0.1
only**; the TLS proxy runs on the host. Enforcement lives at the host
boundary: nothing off-host can open a TCP connection to the Hub at all —
external clients can only reach the proxy, which speaks TLS. **Never
publish the port on 0.0.0.0 with this setting** — that would expose plain
HTTP on the LAN.

### Topology B — host networking (hardened, Linux)

```yaml
# compose.yaml variant
services:
  hub:
    network_mode: host
    environment:
      HUB_BIND_ADDR: 0.0.0.0:8080   # or the LAN IP
      HUB_DATABASE_URL: postgres://hub:hub@127.0.0.1:5432/lumenark_hub
      # HUB_REQUIRE_TLS stays at its default 1
    # no ports: section — host networking needs none
```

(Quadlet equivalent: `Network=host` in the hub unit; run the db the same
way or via `host.containers.internal`.) The Hub again enforces TLS itself:
the same-host proxy's upstream connections arrive from loopback and pass;
a direct remote plain-HTTP connection gets `426 tls_required`. This keeps
enforcement inside the Hub even if the proxy is misconfigured. Host
networking is Linux-only (no Docker Desktop).

### Caddy (automatic certificates)

```
# /etc/caddy/Caddyfile — Caddy provisions and renews Let's Encrypt
# certificates automatically; DNS for hub.example.com must point at this
# host and ports 80/443 must be reachable.
hub.example.com {
    reverse_proxy 127.0.0.1:8080
}
```

### nginx (certbot)

```nginx
# /etc/nginx/conf.d/lumenark-hub.conf
server {
    listen 443 ssl;
    server_name hub.example.com;
    ssl_certificate     /etc/letsencrypt/live/hub.example.com/fullchain.pem;
    ssl_certificate_key /etc/letsencrypt/live/hub.example.com/privkey.pem;

    # Must cover the largest body the Hub accepts: renditions (default
    # 10 MiB) and file-relay originals (default 512 MiB). Otherwise the
    # proxy rejects large uploads with 413 before the Hub sees them.
    client_max_body_size 512m;

    location / {
        proxy_pass http://127.0.0.1:8080;
        proxy_set_header Host $host;
    }

    # Change-notification stream (SSE): disable buffering and raise the
    # read timeout, otherwise hints buffer until the proxy buffer fills
    # and idle streams are cut. Caddy flushes immediately — no equivalent
    # setting needed there.
    location /api/v1/events {
        proxy_pass http://127.0.0.1:8080;
        proxy_set_header Host $host;
        proxy_buffering off;
        proxy_read_timeout 3600s;
    }
}
server {
    listen 80;
    server_name hub.example.com;
    return 301 https://$host$request_uri;
}
```

```bash
certbot --nginx -d hub.example.com   # obtains and auto-renews the certificate
```

### Same-host proxy notes

- **Loopback upstream:** the proxy's connections to the Hub come from
  127.0.0.1, so they pass `require_tls` in topology B — this is the
  intended "same-host reverse proxy" case (OQ-14).
- **Rate-limit buckets:** the Hub keys rate limits on the TCP peer address
  and deliberately ignores `X-Forwarded-For` (client-supplied headers are
  spoofable and must not bypass limits). Requests **with a valid key** are
  limited per key (`HUB_KEY_RATE_LIMIT_PER_MIN`), so authenticated clients
  behind a proxy do not share one bucket; requests **without a valid key**
  share the per-IP bucket (`HUB_RATE_LIMIT_PER_MIN`), which behind a proxy
  is the loopback bucket. If per-client limits for unauthenticated traffic
  matter, add them at the proxy (e.g. nginx `limit_req_zone`/`limit_req`)
  and raise `HUB_RATE_LIMIT_PER_MIN` accordingly.
- **Notification stream:** `GET /api/v1/events` is a long-lived SSE
  response. nginx must not buffer it (see the `location /api/v1/events`
  block above: `proxy_buffering off`, raised `proxy_read_timeout`);
  Caddy flushes immediately. The stream is exempt from the Hub's
  per-minute request limiter and bounded by the per-key stream cap
  (`HUB_MAX_EVENT_STREAMS_PER_KEY`) instead.
- **Escape hatch:** `HUB_REQUIRE_TLS=0` disables the Hub's own refusal
  (default `1`). Use it only for topology A or exotic setups (e.g. a
  remote TLS proxy) — with the caveat that the Hub then accepts plain HTTP
  from any peer that can reach it, so network-level restrictions (bind
  address, firewall, loopback-only publish) must carry the enforcement.

## Environment variables

All configuration is environment-only; the container image sets
`HUB_DATA_DIR=/data`.

| Variable | Default | Meaning |
|---|---|---|
| `HUB_DATABASE_URL` | — (required) | `postgres://user:pass@host:5432/dbname` |
| `HUB_BIND_ADDR` | `127.0.0.1:8080` | Listen address; use `0.0.0.0:8080` in containers |
| `HUB_DATA_DIR` | `./var` | Rendition + relay storage (`/data` in the image) |
| `HUB_RATE_LIMIT_PER_MIN` | `10` | Per-peer-IP rate limit for requests without a valid key (incl. failed authentication) |
| `HUB_KEY_RATE_LIMIT_PER_MIN` | `600` | Per-key rate limit for requests with a valid bearer key |
| `HUB_MAX_PUSH_BYTES` | `33554432` (32 MiB) | Change-push body cap; over → `413 too_large` |
| `HUB_MAX_RENDITION_BYTES` | `10485760` (10 MiB) | Rendition upload cap (also the route body limit) |
| `HUB_GALLERY_PAGE_SIZE` | `100` | Gallery grid page size |
| `HUB_MAX_FILE_RELAY_BYTES` | `536870912` (512 MiB) | File-relay upload cap (originals are large) |
| `HUB_FILE_REQUEST_TTL_SECONDS` | `604800` (7 days) | Stale file-request TTL for housekeeping |
| `HUB_REQUIRE_TLS` | `1` | `0` disables plain-HTTP refusal for non-loopback peers |
| `HUB_MAX_EVENT_STREAMS_PER_KEY` | `4` | Concurrent change-notification streams allowed per API key (429 beyond) |

## Bare metal (.deb / .rpm packages)

Pre-built packages for every version tag are attached to the
[GitHub release](https://github.com/Apertune-Dev/Lumenark-Hub/releases)
(release-automation change); building them yourself remains fully supported.
Built by `scripts/build-packages.sh` (M6 slice 5, OQ-16) into `./out/`:
`lumenark-hub_<version>_amd64.deb` (dpkg-deb) and
`lumenark-hub-<version>-1.*.x86_64.rpm` (rpmbuild). Both lay out the same
filesystem and run as a dedicated non-root `hub` user with a hardened
systemd unit:

```
/usr/lib/lumenark-hub/hub                   release binary
/usr/lib/systemd/system/lumenark-hub.service
/usr/share/doc/lumenark-hub/{NOTICE,LICENSE}
/etc/lumenark-hub/hub.env                   example config (conffile)
/var/lib/lumenark-hub/                      state dir (hub:hub, 0750)
```

**Required components:** Linux x86_64 with systemd; PostgreSQL ≥ 16 (the
same major as the compose image); network access to the database.

**Debian/Ubuntu:**

```bash
sudo dpkg -i out/lumenark-hub_0.1.1~alpha1_amd64.deb     # or: sudo apt install ./out/lumenark-hub_0.1.1~alpha1_amd64.deb
sudo -u postgres createuser hub                     # database role
sudo -u postgres createdb -O hub lumenark_hub       # database
sudoedit /etc/lumenark-hub/hub.env                  # set HUB_DATABASE_URL
sudo systemctl enable --now lumenark-hub
```

**Fedora/RHEL:**

```bash
sudo dnf install ./out/lumenark-hub-0.1.1~alpha1-1.*.x86_64.rpm
sudo -u postgres createuser hub
sudo -u postgres createdb -O hub lumenark_hub
sudoedit /etc/lumenark-hub/hub.env
sudo systemctl enable --now lumenark-hub
```

The `out/` names above are what `scripts/build-packages.sh` produces locally.
Assets downloaded from a GitHub release page show `.` instead of `~` in the
filename (GitHub sanitizes `~` on upload — for this release the .deb downloads
as `lumenark-hub_0.1.1.alpha1_amd64.deb`); the package's internal version is
unchanged, so the install commands work the same with the downloaded name.

The package creates the `hub` system user and enables the unit but does
**not** start it — the example `hub.env` must be edited first. The unit
reads `EnvironmentFile=/etc/lumenark-hub/hub.env`, runs
`ExecStart=/usr/lib/lumenark-hub/hub` as `User=hub`, and keeps
`ProtectSystem=strict` with write access only to the state directory.
Stops are graceful (SIGTERM drains in-flight requests). TLS: keep
`HUB_BIND_ADDR=127.0.0.1:8080` and put a same-host proxy in front, or bind
the LAN address with the default `HUB_REQUIRE_TLS=1` — see
[TLS termination](#tls-termination). Back up the database **and**
`/var/lib/lumenark-hub` per [backup-restore.md](backup-restore.md).
Logs: `journalctl -u lumenark-hub`.

## Monitoring and logs

- `GET /api/v1/health` — liveness (`ok`); used by the compose/Quadlet
  healthchecks.
- `GET /api/v1/version` — `{"api_version","hub_version"}` for fleet
  inventories and client compatibility checks ([versioning.md](versioning.md)).
- Logs go to stderr: `podman logs <container>` /
  `journalctl --user -u lumenark-hub` / `journalctl -u lumenark-hub`
  (bare metal). Audit events are in the database (`GET /api/v1/audit`).
