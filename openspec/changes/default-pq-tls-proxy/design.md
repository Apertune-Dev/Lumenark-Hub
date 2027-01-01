# Default Stack Post-Quantum TLS — Design

Owner decisions of 2027-01-01 (proposal "Owner decisions", ADR-014) are reflected
throughout; the only remaining open point is the milestone number. Section numbers
are referenced from `proposal.md` and `tasks.md`.

## 1. Topology

Owner decision (2027-01-01): **host networking is the default** so the Hub keeps real
peer addresses and the in-code `426` enforcement. The default stack (Linux):

```text
internet / LAN
      │  TLS 1.3 (X25519MLKEM768 preferred, classical fallback)
      ▼
  proxy (Caddy, host network)     binds :443 (:80 only for public ACME certs)
      │  plain HTTP to 127.0.0.1:8080 — loopback peer, passes HUB_REQUIRE_TLS=1
      ▼
  hub (host network)              binds 127.0.0.1:8080 by default; HUB_REQUIRE_TLS=1
      │  sees real peer addresses: loopback passes, direct remote plain HTTP → 426
      ▼
  db (bridge network)             port published on 127.0.0.1:5432 ONLY
                                  (PostgreSQL never exposed on the LAN)
```

- **Hub + proxy: `network_mode: host`.** The proxy reaches the Hub over loopback,
  which `HUB_REQUIRE_TLS=1` allows; an operator who binds the Hub wider gets the
  verified M6 behavior — direct remote plain-HTTP peers are refused with
  `426 tls_required`. Binding `127.0.0.1:8080` by default means nothing off-host can
  open a TCP connection to the Hub at all; the `426` enforcement is defense in depth.
- **Database stays bridged** with its port published on **127.0.0.1 only**; the
  host-network Hub connects via `postgres://hub:hub@127.0.0.1:5432/lumenark_hub`.
  Rejected alternative: all three on host networking — stock PostgreSQL listens on
  all interfaces there, which would expose it on the LAN unless reconfigured
  (`listen_addresses='localhost'`); the loopback-published bridge port avoids that
  footgun and avoids conflicting with any local PostgreSQL install.
- **Host port conflicts are the operator's concern** (443 on the host; 5432/8080 only
  if bound wider than loopback) — documented in docs/deployment.md.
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
	# Go >= 1.24 default groups already prefer X25519MLKEM768;
	# explicit tls directive only if a pin needs hardening:
	# tls { groups x25519_mlkem768 x25519 secp256r1 }
}
```

Certificate modes (open point 2):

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

Each result is recorded in the PR; what was not tried is named there.

## 4. Licensing

Caddy is Apache-2.0 (compatible with ADR-001). Before merge: entry in
`docs/dependencies.md` with attribution and obligations per `docs/licensing.md`.
The Caddy image is referenced by the compose/Quadlet stack, not bundled into the Hub
image, so the generated `NOTICE` (Hub distributions) is unaffected — the entry records
the supplied asset either way.

## 5. Documentation updates

- `docs/deployment.md`: TLS section rewritten around the bundled proxy (host-network
  default topology diagram, bridge variant for hosts without host networking,
  certificate modes and trust, verification commands, host-port-conflict note,
  operator-responsibility statement for own setups); bare-metal section keeps a
  PQ-capable proxy example and states the choice is the operator's.
- `compose.yaml` header comment: updated TLS note (proxy included, host networking
  default, Hub loopback-bound, database loopback-published).
- `docs/requirements.md` §5.1: human-readable summary line for the new platform
  requirement (finale).
- `docs/roadmap.md`: milestone entry at finale (the only place status is recorded).
- `docs/feature-map.md`: only if a user-visible row changes (gallery reachable over
  HTTPS by default) — decide at implementation.

## 6. Slice plan

1. **Slice 1 — stack:** `compose.yaml` + Quadlet gain the proxy service (pinned
   image, Caddyfile, certificate modes), host networking for Hub + proxy, Hub
   loopback-bound with `HUB_REQUIRE_TLS=1`, database loopback-published on the bridge
   network; documented bridge variant for hosts without host networking; header
   comments.
2. **Slice 2 — proof + docs:** live verification per §3 (PQ handshake, fallback,
   self-generated cert, boundary), `docs/deployment.md` rewrite, `docs/dependencies.md`
   Caddy entry.
3. **Slice 3 — finale:** merge the platform delta into `openspec/specs/platform/spec.md`,
   `docs/requirements.md` summary line, ADR-014 status → Accepted, archive the change,
   roadmap milestone entry.

Each slice is an independently green PR (all five checks) based on `main`, merged in
order; no implementation before this change is approved (ADR-002).
