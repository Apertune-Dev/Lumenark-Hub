# Deployment

Operating Lumenark Hub (platform spec: two deployment modes, TLS required for
non-localhost connections, M6; bundled post-quantum TLS proxy in the default
stack, ADR-014/M12). This document covers the **container** mode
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
# volume, environment-only configuration). This single-container form is a
# CUSTOM setup without the bundled proxy — you own TLS termination for it
# (ADR-014 decision 3); the example publishes on loopback only with
# HUB_REQUIRE_TLS=0, so put your own TLS proxy in front (see
# [TLS termination](#tls-termination)):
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

# Recommended: the compose stack (postgres:16 + hub + bundled Caddy TLS
# proxy, named volumes, healthchecks, hub waits for a healthy db)
podman compose up -d --build
curl -k https://localhost/api/v1/health    # ok (-k: self-generated cert, see TLS)
curl -k https://localhost/api/v1/version   # {"api_version":"1","hub_version":"..."}
podman compose down                          # graceful: SIGTERM drains requests
```

Rootless Linux note: the proxy binds :443 on the host, which rootless
podman cannot do while `net.ipv4.ip_unprivileged_port_start=1024` — start
with `HUB_DOMAIN=localhost:8443 podman compose up -d --build` and curl
`https://localhost:8443` instead (see
[Host-port conflicts](#host-port-conflicts-operators-concern)).

The default stack (ADR-014) binds the hub to **127.0.0.1:8080** with
`HUB_REQUIRE_TLS=1` and terminates TLS at the **bundled Caddy proxy** on
:443 — read the [TLS section](#tls-termination) before changing any of
that. Hosts without host networking (podman machine on macOS/Windows) use
`podman compose -f compose.bridge.yaml up -d --build` instead. A single
container without the proxy also works if PostgreSQL is reachable from it
(rootless podman reaches the host as `host.containers.internal`) — that is
a custom setup whose TLS you own:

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

`packaging/quadlet/` mirrors the compose stack as four units:
`lumenark-hub.network` (db only), `lumenark-hub-db.container`,
`lumenark-hub.container`, and `lumenark-hub-proxy.container` (the bundled
Caddy TLS proxy), plus `packaging/Caddyfile`.

```bash
podman build -t localhost/lumenark-hub:latest .
mkdir -p ~/.config/containers/systemd
cp packaging/quadlet/* packaging/Caddyfile ~/.config/containers/systemd/
systemctl --user daemon-reload
systemctl --user start lumenark-hub-proxy.service   # pulls in hub -> db -> network via Requires/
systemctl --user status lumenark-hub-proxy.service
journalctl --user -u lumenark-hub -f          # logs
```

The hub unit `Restart=always`: if the database is not yet accepting
connections the hub exits and systemd restarts it until the db is healthy.
Stops are graceful (SIGTERM drains in-flight requests). The same TLS rules
as compose apply: host networking (`Network=host`), hub bound to
`127.0.0.1:8080` with `HUB_REQUIRE_TLS=1`, the db published on
`127.0.0.1:55433` (change it in the db unit's `PublishPort` AND the hub
unit's `HUB_DATABASE_URL` together), and the proxy binding :443 on the
host — see [TLS termination](#tls-termination), including the
privileged-port caveat for rootless podman.

## TLS termination

A bearer API key is replayable by anyone who intercepts it, so the platform
spec requires TLS for every non-localhost connection. The Hub **does not
terminate TLS itself** (OQ-14). Since ADR-014 (M12) the **default container
stack bundles a TLS-terminating reverse proxy** — Caddy, pinned by digest —
in front of the Hub:

- **Post-quantum confidentiality by default:** the pinned Caddy is built
  with Go ≥ 1.24, whose `crypto/tls` offers the hybrid key exchange
  **X25519MLKEM768** (ML-KEM-768 combined with X25519) as the preferred
  TLS 1.3 group, with classical fallback (X25519, secp256r1) — clients
  without ML-KEM support still connect. This protects session
  confidentiality against "harvest now, decrypt later"; certificate
  signatures remain classical (TLS has no standardized post-quantum
  signature scheme).
- **Self-generated certificate by default:** with no operator certificate,
  Caddy uses its automatic **local CA** (see
  [Certificate modes and trust](#certificate-modes-and-trust)).
- **Operator setups own their encryption:** anyone who runs their own
  proxy, provides their own certificates, or installs bare metal is
  responsible for their own encryption choices (ADR-014 decision 3) —
  stated explicitly here and in the bare-metal section below.

**Verified topology facts** (podman 6.2 rootless, M6 slice 4 verification):

- **Bridge networking + published ports hides peer addresses.** Through
  container NAT the Hub sees the gateway IP — even connections to a
  `127.0.0.1`-published port arrive from a non-loopback address. With the
  default `HUB_REQUIRE_TLS=1` every request would get `426 tls_required`.
- **Host networking preserves peer addresses.** With `network_mode: host`
  the Hub sees the real client IP: loopback peers pass, direct remote
  plain-HTTP peers get `426 tls_required` (both verified live).

### Default topology — host networking with the bundled proxy (Linux)

```
client ──TLS 1.3 (X25519MLKEM768 preferred, classical fallback)──▶ proxy :443 (host)
                                                                     │ plain HTTP
                                                                     ▼ loopback
                                                               hub 127.0.0.1:8080 (host)
                                                                     │
                                    127.0.0.1:$HUB_DB_PUBLISH_PORT ──┘
                                                               db (bridge)
```

`compose.yaml` (and the Quadlet units) run hub + proxy with
`network_mode: host`; the hub binds `127.0.0.1:8080` with
`HUB_REQUIRE_TLS=1`; the database stays on the bridge network, published on
the configurable loopback port `HUB_DB_PUBLISH_PORT` (default **55433** —
deliberately not 5432, which collides with a common local PostgreSQL, and
not 55432, the AGENTS.md dev database). Effects, verified live (M12):

- Proxied traffic reaches the Hub from the proxy's **loopback** address and
  passes `HUB_REQUIRE_TLS=1` (the Hub never sees real client IPs through a
  same-host proxy).
- With the default loopback bind, **nothing off-host can open a TCP
  connection to the Hub at all** (connection refused); an operator who
  binds the Hub wider gets `426 tls_required` for direct remote plain
  HTTP — defense in depth, verified live.
- PostgreSQL is never exposed on the LAN (loopback publish only).

### Bridge variant — hosts without host networking

`compose.bridge.yaml` (podman machine on macOS/Windows, or any host without
host networking): the proxy is published on 443, the **Hub port is not
published at all**, and `HUB_REQUIRE_TLS=0` — through container NAT the Hub
sees the proxy's container IP, so in-code enforcement cannot see real peers
there (the verified bridge-NAT limitation above). Safety relies on the
publishing boundary: nothing off-host can reach the Hub except through the
TLS proxy. This variant is strictly tighter than the old "publish the Hub
on 127.0.0.1" setup. Verified live (M12): the stack starts, the gallery is
reachable over HTTPS through the proxy, and the Hub port is refused from
off-host.

### Certificate modes and trust

- **Default (self-generated):** Caddy's local CA issues a certificate for
  `HUB_DOMAIN` (default `localhost`). The root certificate lives in the
  proxy's data volume at `/data/caddy/pki/authorities/local/root.crt`
  (compose volume `caddy-data`; Quadlet volume `lumenark-hub-proxy-data`).
  Extract it (e.g. `podman cp` from the running proxy container) and
  install it on each client: on Fedora, `sudo trust anchor root.crt`; in
  browsers, import it as a trusted authority; for the Lumenark app,
  configure it to trust the root (client-side trust/TOFU is a
  **Lumenark-repo** change, coordinated there, out of scope here). Until a
  client trusts the root, use `curl -k` / expect browser warnings
  knowingly.
- **Operator-provided:** mount your own certificate/key into the proxy and
  set `HUB_DOMAIN`, or set `HUB_DOMAIN` to a public DNS name for automatic
  ACME certificates (then remove `auto_https disable_redirects` from
  `packaging/Caddyfile` so :80 can serve redirects and HTTP challenges, and
  publish/bind 80 as well). These choices — and their security — are
  **yours** (ADR-014 decision 3).
- Clients must use the **domain name** (`https://localhost`, not
  `https://127.0.0.1`): certificate selection is name-based (SNI), and an
  IP-literal URL sends no SNI, so the proxy cannot select the certificate
  and verification fails.

### Verification commands

```bash
# (client needs OpenSSL ≥ 3.5 for the X25519MLKEM768 group)
# Post-quantum handshake negotiates the hybrid group:
openssl s_client -connect localhost:443 -servername localhost -groups X25519MLKEM768 </dev/null 2>/dev/null | grep Negotiated
# -> "Negotiated TLS1.3 group: X25519MLKEM768"
# Classical-only client still connects (fallback):
openssl s_client -connect localhost:443 -servername localhost -groups X25519 </dev/null 2>/dev/null | grep "^New,"
# Client requests through the proxy:
curl -k https://localhost/api/v1/health     # ok
curl -k https://localhost/api/v1/version
# Boundary: the Hub port refuses off-host connections while the proxy answers:
curl -v http://<lan-ip>:8080/api/v1/health  # connection refused (default bind)
```

### Host-port conflicts (operator's concern)

- **443 on the host** (the proxy). Binding a privileged port needs rootful
  podman, `CAP_NET_BIND_SERVICE`, or `net.ipv4.ip_unprivileged_port_start=0`;
  rootless podman cannot bind 443 while the sysctl is 1024 (map an
  unprivileged host port instead — e.g. `HUB_DOMAIN=localhost:8443` for the
  host-networked stack, or `"8443:443"` in the bridge variant; podman
  machine forwards privileged ports for you).
- **Caddy's admin API** on `127.0.0.1:2019` (loopback only, default).
- **The db loopback port** `HUB_DB_PUBLISH_PORT` (default 55433) — change it
  in the db publish AND the hub's `HUB_DATABASE_URL` together.
- **8080** only if you bind the Hub wider than loopback.

### Your own proxy (operator responsibility)

If you run your own proxy instead of the bundled one, TLS termination and
certificate choices are **yours** (ADR-014 decision 3). For post-quantum
confidentiality, choose a TLS stack that offers **X25519MLKEM768** (e.g.
Caddy built with Go ≥ 1.24 — the bundled image; nginx with OpenSSL ≥ 3.5).
The Hub side is unchanged: keep the Hub on loopback with `HUB_REQUIRE_TLS=1`
(host networking) or unpublished with `HUB_REQUIRE_TLS=0` (bridge variant),
exactly as above.

#### Caddy (automatic certificates)

```
# /etc/caddy/Caddyfile — Caddy provisions and renews Let's Encrypt
# certificates automatically; DNS for hub.example.com must point at this
# host and ports 80/443 must be reachable. Built with Go ≥ 1.24, Caddy
# offers X25519MLKEM768 by default (the bundled image does).
hub.example.com {
    reverse_proxy 127.0.0.1:8080
}
```

#### nginx (certbot)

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
  127.0.0.1, so they pass `require_tls` in the host-networked default
  topology — this is the intended "same-host reverse proxy" case (OQ-14).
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
  (default `1`). Use it only for the bridge variant or exotic setups (e.g.
  a remote TLS proxy) — with the caveat that the Hub then accepts plain
  HTTP from any peer that can reach it, so network-level restrictions
  (bind address, firewall, loopback-only publish) must carry the
  enforcement.

## Environment variables

All configuration is environment-only; the container image sets
`HUB_DATA_DIR=/data`.

| Variable | Default | Meaning |
|---|---|---|
| `HUB_DATABASE_URL` | — (required) | `postgres://user:pass@host:5432/dbname` |
| `HUB_BIND_ADDR` | `127.0.0.1:8080` | Listen address; the default stack binds `127.0.0.1:8080` (host networking), the bridge variant uses `0.0.0.0:8080` inside the container network |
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
Stops are graceful (SIGTERM drains in-flight requests). TLS: **termination
and certificate choices are yours** on bare metal (ADR-014 decisions 3 and
5) — keep `HUB_BIND_ADDR=127.0.0.1:8080` and put a same-host proxy in
front, or bind the LAN address with the default `HUB_REQUIRE_TLS=1` — see
[TLS termination](#tls-termination). For post-quantum confidentiality,
choose a proxy whose TLS stack offers **X25519MLKEM768** (e.g. Caddy built
with Go ≥ 1.24, or nginx with OpenSSL ≥ 3.5; the proxy examples above).
Back up the database **and**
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
