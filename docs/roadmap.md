# Roadmap

This file is the **only** place where project status is recorded.

**Current status: M1, M2, M3, M3.5, M4, M5, M6 and M7 complete — the Hub roadmap is done.**
Milestones become binding through the
OpenSpec workflow (propose → apply → archive). All eight OpenSpec changes (M1 core
server & identity, M2 web gallery, M3 sharing, M3.5 bearer API key auth, M4 collaboration
& sync, M5 conflict resolution, M6 packaging & docs, M7 change notifications) are complete and archived — see the
milestone table. M3.5
(bearer API key auth, ADR-012) replaced the shipped request-signing mechanism before M4
built on it. M4 (collaboration & sync) delivered Hub-side collaborative projects,
invitations, change log with sync cursors, idempotent push/pull, baseline snapshots,
field-level conflict detection, and store-and-forward file requests; its blocking open
questions (OQ-1, OQ-8) were decided on 2026-12-27. M5 (conflict resolution) is complete
and archived — overwrite resolutions via a push marker, outcome reports for the
non-storing outcomes, stateless conflict state with audit-logged detections and
resolutions, a resolution marker column, and a project-scoped audit view; its design
questions (OQ-9…OQ-13) were decided on 2026-12-27. The confirmation dialog UX itself
remains Lumenark-app scope. M6 (packaging & docs) is complete
and archived — rendition body-limit fix and `auth_nonces` drop (OQ-18), TLS peer
enforcement with 426 `tls_required` plus a public `/api/v1/version` endpoint
(OQ-14, OQ-17), a generated `NOTICE` with drift checks, versioning and
backup/restore docs, a pinned multi-stage Containerfile with compose and Quadlet
units (OQ-15), .deb/.rpm packages with a hardened systemd unit (OQ-16), and
deployment docs with Caddy/nginx TLS examples; its design questions
(OQ-14…OQ-18) were decided on 2026-12-27. M7 (change notifications) is complete
and archived — a server-initiated SSE hint channel (`GET /api/v1/events`) so
collaborators pull immediately when another client's edit lands instead of waiting
for their next scheduled poll; hints carry only the project id and head seq (never
payloads), membership is filtered at send time, pull stays authoritative, and
offline-first is preserved; its open points were answered with the recommended
options (SSE transport, change hints only, one multiplexed stream per key, stream
cap 4). Remaining work is Lumenark
desktop-app scope, coordinated in the Lumenark repository.

## Milestones

| Milestone | Scope | Status |
|---|---|---|
| M1: Core server & identity | Rust HTTP API skeleton, PostgreSQL schema and migrations, device key generation/verification, owner enrollment, device pairing (single-use, short-lived codes), key revocation, owner key recovery flow | ✅ Done — [archived change](../openspec/changes/archive/2026-12-27-m1-core-server-identity/proposal.md) |
| M2: Web gallery | Rendition pipeline (web-sized images), gallery grid/detail views, share-link access, server-side permission enforcement, owner-controlled metadata visibility (GPS stripped by default), accessibility | ✅ Done — [archived change](../openspec/changes/archive/2026-12-27-m2-web-gallery/proposal.md) |
| M3: Sharing | Share management (change tier/expiration, contribution counts), guest contribution lifecycle (in-session guest edit/delete, owner moderation with tombstones), photo removal for live shares; desktop Share dialog (Lumenark repo) and catalog feedback sync (M4) excluded | ✅ Done — [archived change](../openspec/changes/archive/2026-12-27-m3-sharing/proposal.md) |
| M3.5: Bearer API key auth | Replace ed25519-v1 request signing with client-generated bearer API keys (ADR-012): auth middleware, enrollment/pairing/recovery request shapes, hash-only key storage, CLI, all signed-request tests, `docs/api.md` auth section | ✅ Done — [archived change](../openspec/changes/archive/2026-12-27-m3-5-bearer-auth/proposal.md) |
| M4: Collaboration & sync | Project sharing with specific users, change log with deterministic ordering, sync cursors, push/pull with idempotent push, baseline snapshot sync, offline-first local writes, change propagation between Lumenark apps, collaborator removal, field-level conflict detection, collaboration file cache TTL (default 1 day) with on-demand re-fetch, photo deletion notices that clean up local edits without deleting remote files, Hub store-and-forward file requests (ADR-011) | ✅ Done — [archived change](../openspec/changes/archive/2026-12-27-m4-collaboration-sync/proposal.md) |
| M5: Conflict resolution | Conflict detection, user confirmation dialog (overwrite server / stay out of sync / load from server, one or all), resolution propagation as change records, audit logging, re-presentation of deferred conflicts | ✅ Done — [archived change](../openspec/changes/archive/2026-12-27-m5-conflict-resolution/proposal.md) |
| M6: Packaging & docs | podman image + compose/Quadlet setup, bare-metal installers and service units, TLS/reverse-proxy guides, backup/restore docs, API versioning policy, `NOTICE` generation | ✅ Done — [archived change](../openspec/changes/archive/2026-12-27-m6-packaging-docs/proposal.md) |
| M7: Change notifications | Server-initiated SSE hint channel (`GET /api/v1/events`): collaborators pull immediately on another client's edit instead of waiting for the next scheduled poll; hints only (project id + head seq, never payloads), membership-filtered at send time, pull stays authoritative, offline-first preserved | ✅ Done — [archived change](../openspec/changes/archive/2026-12-27-change-notifications/proposal.md) |

Milestones M1–M3 deliver the web gallery and sharing requirements (WEB, SHARE, ID);
M4–M5 deliver collaboration and sync (COLLAB, SYNC); M6 delivers platform and packaging
requirements (platform spec, SEC, REL, COMP); M7 delivers near-real-time change
propagation (sync spec, server change notifications).

## Open decisions

These need an ADR (or an answer in [`requirements.md`](requirements.md) §7) before the
affected milestone starts:

None currently — OQ-1 and OQ-8 were decided on 2026-12-27 (recorded in
[`requirements.md`](requirements.md) §7) and unblocked M4; OQ-9…OQ-13 were decided on
2026-12-27 with the M5 proposal and unblocked M5; OQ-14…OQ-18 were decided on
2026-12-27 with the M6 proposal and unblocked M6.

Decided since the initial draft (recorded as ADRs): guest contributions are per-author
annotations synced to the owner (ADR-007); shares are live views of their source
collection (ADR-008); conflicts are detected at field level; expiration is a UTC
date-time; the gallery frontend is server-rendered Rust templates (ADR-009) and
renditions are stored on the local filesystem behind a trait (ADR-010), both accepted
with the M2 change on 2026-12-27; M2 galleries are view-only (OQ-6). Decided
2026-12-27 with the M3 proposal: OQ-4 — no share passwords (the 256-bit link
token is the credential); OQ-5 — expiration is mandatory; OQ-6 — the Hub stays
view-only with no download-prevention measures and watermarking is a
Lumenark-app concern; OQ-7 — notifications deferred past M3 (channel undefined).
Decided 2026-12-27 with the M4 proposal: OQ-1 — original-file sync is opt-in per
project, default off; OQ-8 — file requests are collaborators-only, cache TTL is
per-project configurable (default 1 day), requests queue until a holder is online, and
project entries stay re-fetchable after TTL expiry. Decided 2026-12-27 with the M5
proposal: OQ-9 — overwrite resolutions reach the Hub as a marker on re-push; OQ-10 —
non-storing outcomes are reported via a lightweight audit endpoint; OQ-11 — conflict
state stays stateless with audit-logged detections and resolutions; OQ-12 — resolution
change records carry a nullable `resolution` column; OQ-13 — stay-out-of-sync
deferrals remain client-local. Decided 2026-12-27 with the M6 proposal: OQ-14 — TLS
is enforced by refusing non-localhost plain-HTTP peers (426) with same-host reverse
proxies allowed; OQ-15 — the container uses a multi-stage build with a Fedora
runtime base (debian fallback documented); OQ-16 — bare-metal installs ship as
.deb/.rpm packages built by repo scripts; OQ-17 — the Hub reports its API version via
a public `/api/v1/version` endpoint plus a versioning policy doc; OQ-18 — M6 includes
the rendition body-limit fix and the `auth_nonces` drop.

## Known gaps

- M1–M7 are complete on `main`; the Hub roadmap is done. Explicitly deferred
  (archived M6 and M7 changes, "Deferred" sections): registry publishing / CI release
  pipelines for images and packages, built-in TLS termination (decided against,
  OQ-14), Hub-to-hub federation, mobile apps, telemetry, WebSocket transport and
  additional notification event types (file-request-ready, membership, share-guest).
- The Lumenark desktop app does not yet expose the Share dialog, Hub connection settings,
  conflict resolution dialog, or the "adopt guest rating/label" action (ADR-007) — those
  are Lumenark-side changes that must be coordinated with the Lumenark repository and its
  own OpenSpec process.
