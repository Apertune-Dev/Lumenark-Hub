# Default Stack Post-Quantum TLS — Design

Owner decisions of 2027-01-01 (proposal "Owner decisions", ADR-014) are reflected
throughout; the only remaining open point is the milestone number. Section numbers
are referenced from `proposal.md` and `tasks.md`.

## 1. Topology

Owner decision (2027-01-01): **host networking is the default** so loopback proxy
traffic passes `HUB_REQUIRE_TLS=1` and direct connections keep real peer addresses
for the in-code `426` enforcement. The default stack (Linux):

```text
internet / LAN
      │  TLS 1.3 (X25519MLKEM768 preferred, classical fallback)
      ▼
  proxy (Caddy, host network)     binds :443 (:80 only for public ACME certs)
      │  plain HTTP to 127.0.0.1:8080 — loopback peer, passes HUB_REQUIRE_TLS=1
      ▼
  hub (host network)              binds 127.0.0.1:8080 by default; HUB_REQUIRE_TLS=1
      │  proxied traffic arrives from the proxy's loopback address (real client IPs
      │  are never visible through a same-host proxy); direct connections show real
      │  peers → 426 when bound wider than loopback
      ▼
  db (bridge network)             port published on 127.0.0.1:${HUB_DB_PUBLISH_PORT:-55433}
                                  (loopback only; PostgreSQL never exposed on the LAN)
```

- **Hub + proxy: `network_mode: host`.** The proxy reaches the Hub over loopback,
  which `HUB_REQUIRE_TLS=1` allows; an operator who binds the Hub wider gets the
  verified M6 behavior — direct remote plain-HTTP peers are refused with
  `426 tls_required` (M6 verified this with the Hub bound `0.0.0.0`; with the default
  loopback bind, remote clients are refused at TCP level instead). Binding
  `127.0.0.1:8080` by default means nothing off-host can open a TCP connection to the
  Hub at all; the `426` enforcement is defense in depth.
- **Database stays bridged** with its port published on a **configurable loopback
  port** (`HUB_DB_PUBLISH_PORT`, default **55433** — deliberately not 5432, which
  collides with a common local PostgreSQL install, and not 55432, which is the port
  of the AGENTS.md dev database, so a developer running both hits no conflict); the
  host-network Hub connects via
  `postgres://hub:hub@127.0.0.1:${HUB_DB_PUBLISH_PORT:-55433}/lumenark_hub`.
  Rejected alternative: all three on host networking — stock PostgreSQL listens on
  all interfaces there, which would expose it on the LAN unless reconfigured
  (`listen_addresses='localhost'`); the loopback-published bridge port avoids that
  footgun. The loopback publish can still conflict with anything else already on
  55433 — that remains an operator concern, documented.
- **Host port conflicts are the operator's concern** (443 on the host; the db
  loopback port; 8080 only if the Hub is bound wider than loopback) — documented in
  docs/deployment.md.
- **Bridge variant (documented fallback)** for hosts without host networking (podman
  machine on macOS/Windows): proxy published on 443, Hub port **not published**,
  `HUB_REQUIRE_TLS=0` (through container NAT the Hub sees the proxy's container IP,
  so in-code enforcement cannot see real peers there — the verified topology-A
  limitation). Safety relies on the publishing boundary: nothing off-host can reach
  the Hub except through the TLS proxy. This variant is strictly tighter than today's
  topology A (Hub published on 127.0.0.1).

## 2. Proxy and key exchange (§2 of the decision)

**Caddy**, pinned by digest to a release built with **Go ≥ 1.24** — Go 1.24's
`crypto/tls` enables the hybrid group **X25519MLKEM768** by default on both client and
server, so a PQ-capable client negotiates it with no extra configuration, and a
classical-only client falls back to X25519/secp256r1 automatically. The pin must be
verified at implementation time (image inspect / release notes) and recorded in the PR.

Minimal Caddyfile sketch (final form in implementation):

```caddyfile
{$HUB_DOMAIN:localhost} {
	reverse_proxy 127.0.0.1:8080
}
```

No explicit key-exchange directive is needed: Go ≥ 1.24's default groups already
prefer X25519MLKEM768. If a pin ever needs explicit hardening, the `tls` directive's
`curves` subdirective is the mechanism — its exact group-name syntax SHALL be
verified against the pinned Caddy version's documentation at implementation time
(review round 3 found conflicting casings in secondary sources; do not copy a
sketch without verifying).

Certificate modes (owner decision 2027-01-01: local CA):

- **Default (self-generated):** Caddy's automatic local-CA certificate for
  non-public names. The root certificate lives in the proxy's data volume; the docs
  SHALL explain how to install/trust it on each client (browser, Lumenark app).
- **Operator-provided:** a volume-mounted certificate/key or a public domain with
  automatic ACME certificates — the operator's choice and responsibility.

## 3. Verification plan (done means proven)

Config/package changes are proven by trying the running stack, not by unit tests:

1. **PQ handshake:** start the default stack; connect with a client that offers
   X25519MLKEM768 (OpenSSL 3.5+ `openssl s_client -groups X25519MLKEM768`, or an
   equivalent probe) and confirm the negotiated group is X25519MLKEM768.
2. **Fallback:** connect with a classical-only client (e.g. `curl` built against
   OpenSSL < 3.5, or `openssl s_client -groups X25519`) and confirm the handshake
   succeeds with a classical group.
3. **Self-generated certificate flow:** with no operator certificate provided,
   confirm the proxy serves a self-generated certificate and the docs' trust
   instructions work for a browser visit to the gallery.
4. **Client requests:** `curl` the version/health endpoints and a gallery page
   through the proxy, as a Lumenark client / visitor would (feature-map rows the
   change touches: deployment/reachability).
5. **Boundary:** confirm the Hub port is not reachable from off-host (loopback bind;
   connection refused) while the proxy port answers; with the Hub bound wider,
   confirm a direct remote plain-HTTP request gets `426 tls_required`.
6. **Enforcement preserved:** confirm `HUB_REQUIRE_TLS=1` in the default stack —
   loopback proxy traffic passes, direct remote plain HTTP is refused.
7. **Bridge variant exercised:** on a host without host networking (podman machine)
   or via the documented bridge override on Linux, start the bridge variant and
   confirm: the stack starts, the gallery is reachable over HTTPS through the proxy,
   and the Hub port is refused from off-host (unpublished). This proves the
   "Host without host networking" spec scenario, which otherwise has no planned
   proof.

Each result is recorded in the PR; what was not tried is named there.

## 4. Licensing

Caddy is Apache-2.0 (compatible with ADR-001); the postgres image is PostgreSQL
(POSTGRESQL license). Both are **container images**, not crates — and the current
tooling has no way to record them: `scripts/generate_notice.py`
`consistency_errors` fails any `docs/dependencies.md` Approved-table row that does
not resolve in `Cargo.lock` (verified by review: adding a Caddy row breaks
`check_docs.py`), so the license entry cannot go in the Approved table as things
stand. (The gap pre-exists: today's `compose.yaml` already references
`postgres:16` unrecorded.)

**Planned mechanism (slice 1, before any stack change references new images):**

- Add a **"Bundled assets"** section to `docs/dependencies.md` for non-crate
  third-party assets referenced by the deployment stack (container images), with
  columns for asset, version/digest pin, license (SPDX), and obligations/notes —
  satisfying licensing.md's "never add a dependency or asset silently" for images.
- Extend the tooling so the docs check validates that section **bidirectionally**:
  every image actively referenced in `compose.yaml`, `packaging/quadlet/`, and
  `Containerfile` SHALL appear in the Bundled assets table, and every table row
  SHALL be actively referenced by the stack (commented-out references do not
  count). Extend `scripts/generate_notice.py` `consistency_errors` and/or
  `scripts/check_docs.py`, with tests in `scripts/test_check_docs.py` /
  `scripts/test_generate_notice.py`.
- **First-party exemption:** images built from this repository's own `Containerfile`
  (`localhost/lumenark-hub*`) are exempt — first-party, their attributions come from
  the generated `NOTICE` inside the image.
- **Record-with-reference ordering:** an image is recorded in the **same PR that
  first references it** (never silently — the record lands with the reference, so
  every slice stays green under the bidirectional rule). Concretely:
  - **Slice 1** records the images already referenced today: `postgres:16`
    (compose.yaml, Quadlet db), `rust:1-bookworm` (Containerfile builder),
    `fedora:42` (Containerfile runtime) — this also fixes the pre-existing
    unrecorded gap.
  - **Slice 2** records **Caddy** (pinned digest) in the same PR that adds the
    proxy service referencing it.
- The generated `NOTICE` (crate attributions for Hub distributions) is unchanged in
  content — images carry their own licenses inside the image — but the *mechanism*
  claim matters: the entries live in the new section, not the Approved table, and
  the check enforces it.
- Per AGENTS.md, the `scripts/` change must itself be proven (the tool used for its
  job: the check fails without an entry, passes with it) and independently
  reviewed, in the same PR.

## 5. Documentation updates

- `docs/deployment.md`: TLS section rewritten around the bundled proxy (host-network
  default topology diagram, bridge variant for hosts without host networking,
  certificate modes and trust, verification commands, host-port-conflict note
  including the configurable db loopback port, operator-responsibility statement for
  own setups); bare-metal section keeps a PQ-capable proxy example and states the
  choice is the operator's. **Must preserve** today's rate-limit note
  (docs/deployment.md "Rate-limit buckets": per-IP limits key on the TCP peer
  address, `X-Forwarded-For` ignored, unauthenticated requests behind the proxy
  share the proxy's loopback bucket) — the rewrite must not lose it.
- `compose.yaml` header comment: updated TLS note (proxy included, host networking
  default, Hub loopback-bound, database loopback-published).
- `docs/requirements.md` §5.1: human-readable summary line for the new platform
  requirement (finale).
- `docs/roadmap.md`: milestone entry at finale (the only place status is recorded).
- `docs/feature-map.md`: only if a user-visible row changes (gallery reachable over
  HTTPS by default) — decide at implementation.

## 6. Slice plan

1. **Slice 1 — tooling & license record (§4):** add the "Bundled assets" section to
   `docs/dependencies.md`, extend `scripts/generate_notice.py` /
   `scripts/check_docs.py` to validate it bidirectionally against the stack files
   (active references only; first-party `localhost/lumenark-hub*` exempt), with
   tests in `scripts/test_*.py`; record the images already referenced today
   (`postgres:16`, `rust:1-bookworm`, `fedora:42`); prove the tool (check fails
   without an entry, passes with); all five checks green. Lands **before** any stack
   change references new images (licensing.md: never add an asset silently).
2. **Slice 2 — stack:** `compose.yaml` + Quadlet gain the proxy service (pinned
   image, Caddyfile, certificate modes), host networking for Hub + proxy, Hub
   loopback-bound with `HUB_REQUIRE_TLS=1`, database loopback-published on the
   configurable port (`HUB_DB_PUBLISH_PORT`, default 55433); documented bridge
   variant for hosts without host networking; header comments; **Caddy recorded in
   the Bundled assets table in this same PR** (record-with-reference, design §4).
3. **Slice 3 — proof + docs:** live verification per §3 items 1–7 (including the
   bridge variant), `docs/deployment.md` rewrite (preserving the rate-limit note),
   `docs/feature-map.md` decision.
4. **Slice 4 — finale:** merge the platform delta into
   `openspec/specs/platform/spec.md`, `docs/requirements.md` summary line, ADR-014
   status → Accepted, archive the change, roadmap milestone entry.

Each slice is an independently green PR (all five checks) based on `main`, merged in
order; no implementation before this change is approved (ADR-002).
