# Roadmap

This file is the **only** place where project status is recorded.

**Current status: M1–M10 complete; all milestones are implemented on `main` and their
OpenSpec changes are archived.**
Milestones become binding through the
OpenSpec workflow (propose → apply → archive). All OpenSpec changes — M1 core
server & identity through M10 push serialization & stream connections, plus the
photo-removal file-deletion fix — are complete and archived; see the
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
cap 4). M9 (desktop client support) is complete and archived — the contract the
Lumenark desktop client builds against: invited people join with their own identity
(public join endpoint, Hub-owner distinction, owner-only audit log), project member
roles (view / comment+rate / edit) enforced at push time, per-key rate limits and a
32 MiB push cap, targeted event hints (file_requested, file_ready, membership,
feedback), gallery rendition cache busting with one format per photo, recovery-code
renewal and owner rotation, and the H8 file-lifecycle decisions (received files are
never deleted automatically; opt-in `propagate_file_deletion`; `membership_ended` as
the only answer authorizing client file deletion; `file_cache_ttl_seconds`
deprecated) recorded in ADR-013. Remaining work is Lumenark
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
| M8: Release automation | Tag-triggered CI release pipeline (`.github/workflows/release.yml`) gating on the five checks, GitHub releases with package artifacts built by the repo's own script, container image published to `ghcr.io/apertune-dev/lumenark-hub`, deployment/versioning docs updated (PRs #55, #56, #67) | ✅ Done — [archived change](../openspec/changes/archive/2026-12-27-release-automation/proposal.md) |
| M9: Desktop client support | The contract the Lumenark desktop client builds against: invitation join with own identity + Hub-owner distinction, member roles (view / comment+rate / edit) checked at push time, per-key rate limits + 32 MiB push cap, targeted event hints (file_requested / file_ready / membership / feedback), rendition cache busting + one format per photo, recovery-code renewal + owner rotation, H8 file lifecycle (no automatic deletion, opt-in `propagate_file_deletion`, `membership_ended`, TTL deprecated — ADR-013) | ✅ Done — [archived change](../openspec/changes/archive/2026-12-27-desktop-client-support/proposal.md) |
| M10: Push serialization & stream connections | Correctness/availability fix reported by the Lumenark desktop-app agent (finding H9): all change-log and membership writers serialize on the project row lock (`SELECT … FOR UPDATE`) — seq values commit in assignment order so pulls never skip an accepted change, the conflict check runs inside the locked transaction so simultaneous same-field pushes yield one accepted + one conflict, and deletion/authorization writers take the same lock; event streams no longer hold pool connections (acquire/release per database touch) so open streams cannot exhaust `max_connections(5)` and block API traffic | ✅ Done — [archived change](../openspec/changes/archive/2026-12-27-push-serialization-stream-connections/proposal.md) |

Milestones M1–M3 deliver the web gallery and sharing requirements (WEB, SHARE, ID);
M4–M5 deliver collaboration and sync (COLLAB, SYNC); M6 delivers platform and packaging
requirements (platform spec, SEC, REL, COMP); M7 delivers near-real-time change
propagation (sync spec, server change notifications); M8 delivers automated release
publishing (platform spec); M9 delivers the desktop-client contract (identity,
collaboration, platform, sync, and web-gallery specs); M10 delivers push
serialization and stream connection bounds (sync spec).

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

- M1–M10 are complete on `main`; all OpenSpec changes are archived. One follow-up
  remains outside the repo: the owner still needs to flip the
  `ghcr.io/apertune-dev/lumenark-hub` package visibility to public in org package
  settings so the release dry run's image pull can be verified and the throwaway
  `0.0.0-rc.1` image deleted (noted in the archived change's tasks.md). Explicitly
  deferred (archived M6 and M7 changes, "Deferred" sections): built-in TLS
  termination (decided against, OQ-14), Hub-to-hub federation, mobile apps,
  telemetry, WebSocket transport. (Registry publishing / CI release pipelines and
  the additional notification event types — file-request, membership, share-guest
  feedback — were deferred in M6/M7 and have since been delivered by M8 and M9
  respectively.)
- The Lumenark desktop app does not yet expose the Share dialog, Hub connection settings,
  conflict resolution dialog, or the "adopt guest rating/label" action (ADR-007) — those
  are Lumenark-side changes that must be coordinated with the Lumenark repository and its
  own OpenSpec process.
