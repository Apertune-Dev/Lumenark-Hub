# Default Stack Post-Quantum TLS — Proposal

## Why

Owner direction (2027-01-01): in the default setting, with a self-generated key,
communication should be **post-quantum encrypted** out of the box. Operators who set up
a bare-bone server themselves and choose the encryption they want are responsible for
that choice.

Two facts make this worth doing now:

1. **Bearer API keys are replayable if intercepted** (ADR-012), so transport
   confidentiality is the only thing protecting them on remote connections.
2. **Recorded TLS traffic can be harvested now and decrypted later** by a quantum
   computer. TLS 1.3 hybrid key exchange **X25519MLKEM768** (ML-KEM-768 combined with
   X25519) protects session confidentiality against that — an attacker must break both
   components — while classical fallback keeps existing clients connecting. The owner
   chose hybrid over pure ML-KEM on 2027-01-01.

**OQ-14 stands**: the Hub application does not terminate TLS itself (decided
2026-12-27). This change affects the **default deployment package** — `compose.yaml`,
the Quadlet units, and the deployment docs — not Hub application code. The decision is
recorded in [ADR-014](../../../docs/decisions/014-default-stack-post-quantum-tls.md)
(proposed; takes effect on owner approval).

## What Changes

- **ADDED `platform` requirement — Post-Quantum Hybrid TLS in the Default Stack**
  (delta in `specs/platform/spec.md`): the default container stack SHALL terminate TLS
  at a bundled reverse proxy offering X25519MLKEM768 as the preferred TLS 1.3 key
  exchange with classical fallback, using a self-generated certificate when the
  operator provides none; operator-provided setups SHALL be the operator's
  responsibility, stated in the documentation.
- **MODIFIED `platform` requirement — Self-Hosted Deployment Modes**: the
  container scenario now includes the proxy starting and the gallery being reachable
  over HTTPS.
- **MODIFIED `platform` requirement — TLS for Remote Connections**: deployment
  documentation SHALL document the bundled proxy and state that operator-provided
  setups own their encryption choices.
- **`compose.yaml` + `packaging/quadlet/`**: add the proxy service (Caddy, owner
  decision 2027-01-01); **host networking is the default topology** (owner decision
  2027-01-01) so loopback proxy traffic passes `HUB_REQUIRE_TLS=1` and direct
  connections keep real peer addresses for the in-code `426` enforcement; the Hub
  binds `127.0.0.1:8080` by default; the database stays on the bridge network with
  its port published on a configurable loopback port (default 55433 — avoiding both
  a local PostgreSQL on 5432 and the AGENTS.md dev database on 55432); the
  proxy binds 443 on the host (and 80 only if automatic public certificates are
  used). A documented bridge variant (Hub port unpublished, `HUB_REQUIRE_TLS=0`)
  covers hosts without host networking.
- **License-record tooling** (`scripts/generate_notice.py` / `scripts/check_docs.py`
  + tests, design §4): the current Approved table cannot record container images
  (its rows must resolve in `Cargo.lock`), so a **"Bundled assets"** section is added
  to `docs/dependencies.md` and the docs check extended to validate it bidirectionally
  against the stack files (active references only; first-party `localhost/lumenark-hub*`
  exempt). Recording follows reference — an image is recorded in the same PR that
  first references it: slice 1 records the images already referenced today
  (`postgres:16`, `rust:1-bookworm`, `fedora:42`), slice 2 records Caddy with the
  proxy service. The `scripts/` change is proven and reviewed per AGENTS.md.
- **`docs/deployment.md`**: TLS section rewritten for the bundled proxy (topology,
  certificate trust, verification, host-port conflicts), preserving today's
  rate-limit-buckets note; bare-metal section states operator responsibility and
  keeps a PQ-capable example.
- **`docs/requirements.md`**: human-readable summary line for the new requirement
  (finale slice).
- **No Hub application code changes**; `HUB_REQUIRE_TLS` semantics and the `426`
  enforcement are unchanged.

## Non-goals

- Hub-side TLS termination (OQ-14 unchanged) and any change to `HUB_REQUIRE_TLS` or
  the `426 tls_required` enforcement.
- Post-quantum certificate **signatures** — TLS has no standardized post-quantum
  signature scheme; certificates stay classical (Ed25519/ECDSA). This change delivers
  post-quantum confidentiality, not post-quantum authentication.
- Pure-ML-KEM-only mode — it would refuse every existing client at the handshake.
- Lumenark desktop client changes (trusting the self-generated certificate, TOFU or
  pinning) — coordinated in the Lumenark repository, not here.
- Changes to the bare-metal packages themselves; only their documentation.

## Owner decisions (2027-01-01, recorded in ADR-014)

1. **Proxy:** Caddy, pinned to a Go ≥ 1.24 build (X25519MLKEM768 enabled by default,
   automatic certificates, Apache-2.0).
2. **Self-generated certificate:** Caddy local CA, with documented root-certificate
   installation on each client.
3. **Classical fallback allowed:** clients without ML-KEM still connect via classical
   key exchange; nothing is refused for lacking post-quantum support.
4. **Host networking default:** the default stack runs Hub + proxy with
   `network_mode: host` (Linux) so loopback proxy traffic passes `HUB_REQUIRE_TLS=1`
   and direct connections keep real peer addresses for the `426` enforcement;
   a documented bridge variant (Hub port unpublished, `HUB_REQUIRE_TLS=0`) covers
   hosts without host networking.

## Open points (owner decisions, recommendations in parentheses)

1. **Milestone number.** The other active change
   (`stream-shutdown-and-file-requested-audience`) proposes M11; this change would be
   **M12** (recommended) or slotted as you prefer.
