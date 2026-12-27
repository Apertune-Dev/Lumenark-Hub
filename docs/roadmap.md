# Roadmap

This file is the **only** place where project status is recorded.

**Current status: M1 and M2 complete.** Milestones become binding through the
OpenSpec workflow (propose → apply → archive). The first two OpenSpec changes (M1 core
server & identity, M2 web gallery) are complete and archived — see the milestone
table. M3 (sharing management) is next.

## Milestones

| Milestone | Scope | Status |
|---|---|---|
| M1: Core server & identity | Rust HTTP API skeleton, PostgreSQL schema and migrations, device key generation/verification, owner enrollment, device pairing (single-use, short-lived codes), key revocation, owner key recovery flow | ✅ Done — [archived change](../openspec/changes/archive/2026-12-27-m1-core-server-identity/proposal.md) |
| M2: Web gallery | Rendition pipeline (web-sized images), gallery grid/detail views, share-link access, server-side permission enforcement, owner-controlled metadata visibility (GPS stripped by default), accessibility | ✅ Done — [archived change](../openspec/changes/archive/2026-12-27-m2-web-gallery/proposal.md) |
| M3: Sharing | Share creation from the Lumenark UI, permission tiers (`read`, `comment`, `comment+rate`), expiration dates, revocation, guest display-name prompt, comment/rating/color-tag contributions, guest contribution lifecycle (edit/delete/moderation), live share content, guest feedback sync to the owner's catalog | 📋 Planned |
| M4: Collaboration & sync | Project sharing with specific users, change log with deterministic ordering, sync cursors, push/pull with idempotent push, baseline snapshot sync, offline-first local writes, change propagation between Lumenark apps, collaborator removal, field-level conflict detection | 📋 Planned |
| M5: Conflict resolution | Conflict detection, user confirmation dialog (overwrite server / stay out of sync / load from server, one or all), resolution propagation as change records, audit logging, re-presentation of deferred conflicts | 📋 Planned |
| M6: Packaging & docs | podman image + compose/Quadlet setup, bare-metal installers and service units, TLS/reverse-proxy guides, backup/restore docs, API versioning policy, `NOTICE` generation | 📋 Planned |

Milestones M1–M3 deliver the web gallery and sharing requirements (WEB, SHARE, ID);
M4–M5 deliver collaboration and sync (COLLAB, SYNC); M6 delivers platform and packaging
requirements (platform spec, SEC, REL, COMP).

## Open decisions

These need an ADR (or an answer in [`requirements.md`](requirements.md) §7) before the
affected milestone starts:

| ID | Decision | Blocks |
|---|---|---|
| OQ-1 | Original-file sync between collaborators (default off) | M4 |
| OQ-4 | Optional share password protection | M3 |
| OQ-5 | Whether "never expires" is a valid share expiration | M3 |
| OQ-6 | Guest downloads of web-sized images and watermarking (M2 decided: view-only) | M3 |
| OQ-7 | Owner notifications for new guest activity | M3 (deferrable) |

Decided since the initial draft (recorded as ADRs): guest contributions are per-author
annotations synced to the owner (ADR-007); shares are live views of their source
collection (ADR-008); conflicts are detected at field level; expiration is a UTC
date-time; the gallery frontend is server-rendered Rust templates (ADR-009) and
renditions are stored on the local filesystem behind a trait (ADR-010), both accepted
with the M2 change on 2026-12-27; M2 galleries are view-only (OQ-6, revisit in M3).

## Known gaps

- M1 and M2 are complete on `main`; M3–M6 requirements remain unverified
  against running code.
- The Lumenark desktop app does not yet expose the Share dialog, Hub connection settings,
  conflict resolution dialog, or the "adopt guest rating/label" action (ADR-007) — those
  are Lumenark-side changes that must be coordinated with the Lumenark repository and its
  own OpenSpec process.
