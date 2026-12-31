# OpenSpec Project Context

This file provides project-level context for OpenSpec tooling and AI agents.

## Project

- **Name:** Lumenark Hub
- **Description:** Self-hosted companion server for Lumenark (open-source RAW photo editor
  and DAM). Provides a web gallery of web-sized images, permission-based share links with
  expiration, and a collaboration API that syncs edits between Lumenark applications with
  offline-first local storage and user-confirmed conflict resolution.
- **Stage:** see `docs/roadmap.md` — the only place where project status is recorded.

## Tech Stack

- **Backend language:** Rust (matching the Lumenark ecosystem)
- **Async runtime:** tokio
- **Database:** PostgreSQL (server-side state; Lumenark's desktop catalog stays SQLite)
- **Frontend:** browser-based web gallery; framework open (OQ-2, needs an ADR)
- **Deployment:** podman container, or bare-metal installation with PostgreSQL
- **License:** Apache-2.0 (same as Lumenark)

## Spec Domains

| Domain | Description |
|---|---|
| `platform` | Licensing, tech stack, deployment modes, API versioning |
| `identity` | Device keypairs, owner enrollment, pairing, revocation, guest display names |
| `web-gallery` | Browser gallery of web-sized images, permission enforcement |
| `sharing` | Share creation from the Lumenark UI, permission tiers, expiration, revocation |
| `collaboration` | Shared projects edited by multiple Lumenark applications |
| `sync` | Offline-first change sync, cursors, conflict detection and user-confirmed resolution |

## Workflow

This project uses the OpenSpec **propose → apply → archive** workflow:

1. Create a change under `openspec/changes/<name>/` with `proposal.md`, `design.md`,
   `tasks.md`, and delta specs.
2. Implement tasks, checking them off in `tasks.md`. A task is only checked off
   when it is proven (AGENTS.md "Done means proven").
3. Archive: merge deltas into `openspec/specs/`, move the change to
   `openspec/changes/archive/<date>-<name>/`.

## Key Documents (human-readable)

- `docs/vision.md` — project vision and success criteria
- `docs/requirements.md` — functional and non-functional requirements (companion to the
  specs; the specs are normative)
- `docs/architecture.md` — technical architecture and sync protocol
- `docs/licensing.md` — license rules and notice obligations
- `docs/roadmap.md` — status, milestones, open decisions (the only place status is recorded)
- `docs/decisions/` — binding ADRs, with an index in `docs/decisions/README.md`

## Constraints

- No implementation code without an approved spec or active change (ADR-002).
- All specs use OpenSpec format: `### Requirement:` / `#### Scenario:` (4 hashtags).
- Original photo files are never modified, and never leave the owner's device by default
  (non-destructive and privacy guarantee, mirroring Lumenark).
- Identity is key-based; no accounts or passwords (ADR-005).
- Conflicts are never resolved silently; the user confirms (ADR-006).
- Never deviate from a decision in `docs/decisions/` without a new ADR that replaces it.
- Never record project status outside `docs/roadmap.md`.
