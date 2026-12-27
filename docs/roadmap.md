# Roadmap

This file is the **only** place where project status is recorded.

**Current status: M1 implemented, M2 proposed.** Milestones become binding through the
OpenSpec workflow (propose → apply → archive). The first OpenSpec change (M1 core server
& identity) is complete and archived; the second (M2 web gallery) is proposed and
awaiting review — see the milestone table. M1 code is implemented on stacked feature
branches awaiting merge.

## Milestones

| Milestone | Scope | Status |
|---|---|---|
| M1: Core server & identity | Rust HTTP API skeleton, PostgreSQL schema and migrations, device key generation/verification, owner enrollment, device pairing (single-use, short-lived codes), key revocation, owner key recovery flow | ✅ Done — [archived change](../openspec/changes/archive/2026-12-27-m1-core-server-identity/proposal.md) |
| M2: Web gallery | Rendition pipeline (web-sized images), gallery grid/detail views, share-link access, server-side permission enforcement, owner-controlled metadata visibility (GPS stripped by default), accessibility | 📝 Proposal in review — [change](../openspec/changes/m2-web-gallery/proposal.md) |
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
| OQ-2 | Web frontend framework (server-rendered Rust vs. TypeScript SPA) | M2 |
| OQ-3 | Rendition storage backend (filesystem vs. S3-compatible) | M2 |
| OQ-4 | Optional share password protection | M3 |
| OQ-5 | Whether "never expires" is a valid share expiration | M3 |
| OQ-6 | Guest downloads of web-sized images and watermarking | M2/M3 |
| OQ-7 | Owner notifications for new guest activity | M3 (deferrable) |

Proposed defaults for OQ-2 (server-rendered Rust templates,
[ADR-009](decisions/009-gallery-server-rendered-rust-templates.md)), OQ-3 (filesystem
rendition storage behind a trait,
[ADR-010](decisions/010-rendition-storage-local-filesystem.md)), and OQ-6 (view-only
gallery in M2) are part of the M2 change proposal and become binding when it is
approved.

Decided since the initial draft (recorded as ADRs): guest contributions are per-author
annotations synced to the owner (ADR-007); shares are live views of their source
collection (ADR-008); conflicts are detected at field level; expiration is a UTC
date-time.

## Known gaps

- M1 is implemented and tested on stacked feature branches awaiting merge; M2–M6
  requirements remain unverified against running code.
- The Lumenark desktop app does not yet expose the Share dialog, Hub connection settings,
  conflict resolution dialog, or the "adopt guest rating/label" action (ADR-007) — those
  are Lumenark-side changes that must be coordinated with the Lumenark repository and its
  own OpenSpec process.
