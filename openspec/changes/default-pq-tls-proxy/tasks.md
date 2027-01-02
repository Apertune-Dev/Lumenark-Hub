# Default Stack Post-Quantum TLS — Tasks

Apply phase plan. Convention: each slice is an independently green PR (all five
checks), PRs base `main`, merged in order. No implementation before this change is
approved and ADR-014 is accepted (ADR-002). All owner decisions are recorded in the
proposal and ADR-014 (including milestone M12); no open points remain. Slice plan
per design §6. Review rounds 1–3 (PR #84) findings are folded into these slices:
the license-record tooling (design §4) uses record-with-reference ordering so every
slice stays green under the bidirectional rule, the bridge variant gets a planned
live proof (design §3 item 7), and the db loopback port default avoids both the
local-postgres and the AGENTS.md dev-db ports.

## Slice 1 — tooling & license record (design §4)

- [x] `docs/dependencies.md`: new "Bundled assets" section for non-crate third-party
      assets referenced by the deployment stack (columns: asset, version/digest pin,
      license SPDX, obligations/notes)
- [x] `scripts/generate_notice.py` and/or `scripts/check_docs.py`: validate the
      section bidirectionally — every image actively referenced in `compose.yaml`,
      `packaging/quadlet/`, `Containerfile` appears in the table, and every row is
      actively referenced (commented-out references do not count); first-party
      images built from this repo's own `Containerfile` (`localhost/lumenark-hub*`)
      are exempt
- [x] Tests in `scripts/test_check_docs.py` / `scripts/test_generate_notice.py` for
      the new rule (per AGENTS.md: a wrong check is fixed with a test)
- [x] Record the images already referenced today: `postgres:16`, `rust:1-bookworm`
      (Containerfile builder), `fedora:42` (Containerfile runtime) — fixes the
      pre-existing unrecorded gap; Caddy is recorded in slice 2, in the same PR that
      references it (record-with-reference, design §4)
- [x] Prove the tool for its job: the check FAILS without an entry, PASSES with it
      (record both runs in the PR); independent review of the scripts change per
      AGENTS.md "done means proven"
- [x] All five checks green

## Slice 2 — stack: bundled TLS proxy in compose + Quadlet (design §1, §2)

- [x] `compose.yaml`: add the proxy service (Caddy, pinned by digest to a Go ≥ 1.24
      build — pin verified and recorded in the PR), Caddyfile mounted, certificate
      modes per design §2 (self-generated local-CA default, operator-provided via
      volume/env)
- [x] Record Caddy (pinned digest, Apache-2.0) in the "Bundled assets" table **in
      this same PR** (record-with-reference, design §4)
- [x] `compose.yaml`: host networking for Hub + proxy (owner decision); Hub binds
      `127.0.0.1:8080` with `HUB_REQUIRE_TLS=1`; proxy binds 443 (80 only when public
      ACME certificates are used)
- [x] `compose.yaml`: database stays on the bridge network with its port published on
      the configurable loopback port `HUB_DB_PUBLISH_PORT` (default 55433 — not 5432
      local-postgres collision, not 55432 AGENTS.md dev-db collision);
      `HUB_DATABASE_URL` points at `127.0.0.1:$HUB_DB_PUBLISH_PORT`
- [x] Documented bridge variant for hosts without host networking (Hub port
      unpublished, `HUB_REQUIRE_TLS=0`) — compose override file or documented variant
- [x] `packaging/quadlet/`: matching proxy unit + network updates (host networking for
      Hub + proxy, loopback-published database port)
- [x] Header comments rewritten (topology, TLS note, host-port-conflict note)
- [x] All five checks green

## Slice 3 — proof + docs (design §3, §5)

- [x] Live verification against the running default stack, results recorded in the PR
      (design §3 items 1–6): PQ handshake negotiates X25519MLKEM768 (PQ-capable
      probe); classical-only client falls back and connects; self-generated local-CA
      certificate served when none provided; version/health/gallery requests through
      the proxy succeed; Hub port refused from off-host while the proxy port answers;
      `HUB_REQUIRE_TLS=1` enforcement confirmed (loopback passes, direct remote plain
      HTTP → 426 when the Hub is bound wider, TCP-refused at the default loopback
      bind)
- [x] Bridge variant exercised live (design §3 item 7): stack starts, gallery
      reachable over HTTPS through the proxy, Hub port refused from off-host —
      proves the "Host without host networking" spec scenario
- [x] `docs/deployment.md`: TLS section rewritten (host-network default topology,
      bridge variant, certificate modes and trust instructions, verification commands,
      host-port-conflict note incl. the configurable db port, operator-responsibility
      statement); **preserves today's rate-limit-buckets note**; bare-metal section
      keeps a PQ-capable example and states the choice is the operator's
- [x] `docs/feature-map.md` updated if a user-visible row changed (decide during
      implementation)
- [x] All five checks green

Quadlet live try (slice-2 review finding 2): attempted 2027-01-02 via a
private `systemd --user` manager — unsafe in this environment (the private
manager socket-activated duplicate session daemons; all cleaned up, the
owner's real session untouched). The Quadlet half of the "Run as a
container" scenario is therefore proven by `quadlet --dryrun` (all four
units generate the correct podman commands) plus the live compose half; a
live run on the owner's real user manager remains possible with their
explicit authorization.

## Slice 4 — finale

- [ ] Merge the delta (`specs/platform/spec.md`) into `openspec/specs/platform/spec.md`
- [ ] `docs/requirements.md` §5.1: human-readable summary line for the new requirement
- [ ] ADR-014 status Proposed → Accepted (owner approval recorded) — performed early
      by the precursor PR `docs/adr-014-accepted` (owner decision 2027-01-01:
      "mark Accepted now", resolving the ordering against the gate above); the
      finale only verifies the status is Accepted everywhere it is stated
- [ ] Archive the change
      (`git mv openspec/changes/default-pq-tls-proxy openspec/changes/archive/<date>-default-pq-tls-proxy/`)
- [ ] `docs/roadmap.md`: milestone entry (M12, owner decision) — the only place
      status is recorded
- [ ] All five checks green
