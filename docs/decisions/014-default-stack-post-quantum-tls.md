# ADR-014: Post-quantum TLS in the default container stack

- **Status:** Accepted (owner approval recorded 2027-01-01)
- **Deciders:** Project owner
- **Date:** 2027-01-01
- **Amends:** the "operators are responsible for TLS certificates" consequence of
  [ADR-004](004-self-hosted-postgresql-podman.md) for the **default container stack
  only**; leaves OQ-14 (the Hub application does not terminate TLS itself) unchanged

## Context

Owner direction (2027-01-01): in the default setting, with a self-generated key,
communication should be post-quantum encrypted out of the box. Operators who set up a
bare-bone server themselves and choose their own encryption are responsible for that
choice.

The reason this matters: bearer API keys are replayable by anyone who intercepts them
([ADR-012](012-bearer-api-key-authentication.md)), and recorded TLS traffic can be
harvested now and decrypted later by a quantum computer ("harvest now, decrypt later").
TLS 1.3 hybrid key exchange **X25519MLKEM768** (ML-KEM-768 combined with X25519)
protects session confidentiality against that: an attacker must break **both** the
classical and the post-quantum component to recover the session key. The owner chose
hybrid with classical fallback over pure ML-KEM on 2027-01-01, so existing clients
that do not offer ML-KEM keep connecting.

OQ-14 (decided 2026-12-27, recorded in [../requirements.md](../requirements.md) §7)
decided that the Hub **application** does not terminate TLS itself — a reverse proxy
does, and the Hub refuses non-localhost plain HTTP with `426`. That decision stands.
This ADR changes what the **default deployment package** ships in front of the Hub,
not the Hub application.

Owner decisions recorded with this ADR (2027-01-01): hybrid X25519MLKEM768 with
classical fallback (over pure ML-KEM); **Caddy** as the bundled proxy; **Caddy local-CA**
certificates as the self-generated default; classical-only clients SHALL still connect;
**host networking** as the default topology so loopback proxy traffic passes
`HUB_REQUIRE_TLS=1` and direct connections keep real peer addresses for the in-code
`426` enforcement.

## Decision

1. **The default container stack bundles a TLS-terminating reverse proxy.**
   `compose.yaml` and the Quadlet units SHALL include a proxy service in front of the
   Hub. Under the default host-networking topology (decision 6) the Hub binds
   `127.0.0.1:8080` and the proxy binds `:443` directly on the host — nothing is
   "published" and nothing off-host can reach the Hub. In the documented bridge
   variant (hosts without host networking) the Hub's port SHALL NOT be published and
   only the proxy's ports are published.
2. **Hybrid post-quantum key exchange by default.** The proxy SHALL offer
   X25519MLKEM768 as the preferred TLS 1.3 key exchange, with classical key exchange
   (X25519, secp256r1) as fallback, so clients without ML-KEM support still connect.
3. **Self-generated certificate by default.** When the operator provides no
   certificate, the proxy SHALL use a self-generated one (Caddy's automatic local-CA
   certificate). Operators who provide their own certificates, run their own proxy, or
   install bare metal are responsible for their own encryption choices, and the
   documentation SHALL say so explicitly.
4. **Proxy: Caddy** (owner decision, 2027-01-01), pinned to a release built with
   Go ≥ 1.24, whose `crypto/tls` enables X25519MLKEM768 by default. Caddy is
   Apache-2.0 and SHALL be recorded as a bundled asset in
   [../dependencies.md](../dependencies.md) per [../licensing.md](../licensing.md)
   before the implementation PR that references the image merges (the change extends
   the license-record tooling for non-crate assets — see the change design §4).
5. **Bare metal keeps its responsibility model.** The operator terminates TLS
   themselves; the deployment documentation SHALL provide a PQ-capable example
   configuration and state that the choice is theirs.
6. **Host networking is the default topology (owner decision, 2027-01-01).** The
   default stack runs the Hub and the proxy with `network_mode: host` (Linux). The
   genuine effects, stated precisely: proxied client traffic reaches the Hub from the
   proxy's **loopback** address (the Hub never sees real client IPs through a
   same-host proxy — today's deployment docs say the same), so `HUB_REQUIRE_TLS=1`
   passes proxy traffic; **direct** connections show real peer addresses, so an
   operator who binds the Hub wider than loopback gets `426 tls_required` for remote
   plain HTTP (verified live in M6 with the Hub bound `0.0.0.0`, topology B — with the
   default loopback bind, remote clients are refused at TCP level instead). The Hub
   binds `127.0.0.1:8080` by default (nothing off-host can connect at all), with the
   `426` enforcement as defense in depth for operators who bind wider. A documented
   **bridge variant** (Hub port unpublished, `HUB_REQUIRE_TLS=0`, enforcement at the
   publishing boundary) SHALL exist for hosts without host networking
   (e.g. podman machine on macOS/Windows).

## Consequences

- The default stack gains a third container, and clients must trust the self-generated
  certificate: install the Caddy local-CA root certificate on each client, or configure
  the Lumenark app to trust it. Client-side trust (TOFU/pinning) is a **Lumenark-repo**
  change, out of scope here, and must be coordinated with that repository.
- **The default stack becomes Linux-specific** (host networking). Hosts without host
  networking use the documented bridge variant, where the in-code `426` enforcement
  cannot see real peers and safety relies on the Hub port not being published.
- With host networking, host port conflicts become the operator's concern (443 on the
  host; 8080 only if the Hub is bound wider than loopback). The database stays on the
  bridge network with its port published on a **configurable loopback port**
  (default 55433 — avoiding both a local PostgreSQL on 5432 and the AGENTS.md dev
  database on 55432), so PostgreSQL is never exposed on the LAN.
- **Rate limiting behind the proxy:** the Hub keys per-IP rate limits on the TCP peer
  address and ignores `X-Forwarded-For`; behind the bundled proxy, requests without a
  valid key share the proxy's loopback bucket (`HUB_RATE_LIMIT_PER_MIN`, default 10),
  while keyed requests are limited per key. The deployment documentation SHALL
  preserve this note (it exists in today's docs/deployment.md).
- Certificate **signatures remain classical** (Ed25519/ECDSA): TLS has no standardized
  post-quantum signature scheme. This ADR delivers post-quantum **confidentiality**,
  not post-quantum authentication.
- The Caddy image becomes a supplied asset of the default stack: a license review
  entry in the bundled-assets record is required before the implementation PR that
  references it merges; the Hub image itself is unchanged.
