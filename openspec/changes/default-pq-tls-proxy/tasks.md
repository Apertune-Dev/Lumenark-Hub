# Default Stack Post-Quantum TLS — Tasks

Apply phase plan. Convention: each slice is an independently green PR (all five
checks), PRs base `main`, merged in order. No implementation before this change is
approved and ADR-014 is accepted (ADR-002). Owner decisions of 2027-01-01 are
recorded in the proposal and ADR-014; the only open point left is the milestone
number (proposal). Slice plan per design §6.

## Slice 1 — stack: bundled TLS proxy in compose + Quadlet (design §1, §2)

- [ ] `compose.yaml`: add the proxy service (Caddy, pinned by digest to a Go ≥ 1.24
      build — pin verified and recorded in the PR), Caddyfile mounted, certificate
      modes per design §2 (self-generated local-CA default, operator-provided via
      volume/env)
- [ ] `compose.yaml`: host networking for Hub + proxy (owner decision); Hub binds
      `127.0.0.1:8080` with `HUB_REQUIRE_TLS=1`; proxy binds 443 (80 only when public
      ACME certificates are used)
- [ ] `compose.yaml`: database stays on the bridge network with its port published on
      127.0.0.1 only; `HUB_DATABASE_URL` points at 127.0.0.1:5432
- [ ] Documented bridge variant for hosts without host networking (Hub port
      unpublished, `HUB_REQUIRE_TLS=0`) — compose override file or documented variant
- [ ] `packaging/quadlet/`: matching proxy unit + network updates (host networking for
      Hub + proxy, loopback-published database port)
- [ ] Header comments rewritten (topology, TLS note, host-port-conflict note)
- [ ] All five checks green

## Slice 2 — proof + docs (design §3, §4, §5)

- [ ] Live verification against the running default stack, results recorded in the PR:
      PQ handshake negotiates X25519MLKEM768 (PQ-capable probe); classical-only client
      falls back and connects; self-generated local-CA certificate served when none
      provided; version/health/gallery requests through the proxy succeed; Hub port
      refused from off-host while the proxy port answers; `HUB_REQUIRE_TLS=1`
      enforcement confirmed (loopback passes, direct remote plain HTTP → 426 when the
      Hub is bound wider)
- [ ] `docs/deployment.md`: TLS section rewritten (host-network default topology,
      bridge variant, certificate modes and trust instructions, verification commands,
      host-port-conflict note, operator-responsibility statement); bare-metal section
      keeps a PQ-capable example and states the choice is the operator's
- [ ] `docs/dependencies.md`: Caddy entry (Apache-2.0, attribution, obligations) per
      `docs/licensing.md`
- [ ] `docs/feature-map.md` updated if a user-visible row changed (decide during
      implementation)
- [ ] All five checks green

## Slice 3 — finale

- [ ] Merge the delta (`specs/platform/spec.md`) into `openspec/specs/platform/spec.md`
- [ ] `docs/requirements.md` §5.1: human-readable summary line for the new requirement
- [ ] ADR-014 status Proposed → Accepted (owner approval recorded)
- [ ] Archive the change
      (`git mv openspec/changes/default-pq-tls-proxy openspec/changes/archive/<date>-default-pq-tls-proxy/`)
- [ ] `docs/roadmap.md`: milestone entry (number per proposal open point 1) — the only
      place status is recorded
- [ ] All five checks green
