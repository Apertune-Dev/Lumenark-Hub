# Architecture

## High-Level Overview

Lumenark Hub is a self-hosted server with three surfaces: an HTTP API for Lumenark
applications (sharing, collaboration, sync), a browser-based web gallery for guests, and a
PostgreSQL database. Lumenark desktop apps remain local-first; the Hub stores shared
project state, web-sized renditions, and the change log used for sync.

```
┌──────────────────────────────┐   ┌──────────────────────────────┐
│       Lumenark app A         │   │       Lumenark app B         │
│  (owner, device key A)       │   │  (collaborator, device key B)│
│                              │   │                              │
│  Share… dialog               │   │  Hub connection settings     │
│  Hub sync client             │   │  Hub sync client             │
│  Conflict resolution dialog  │   │  Conflict resolution dialog  │
│  Local catalog (local-first) │   │  Local catalog (local-first) │
└──────────────┬───────────────┘   └──────────────┬───────────────┘
               │  HTTPS (signed with device key)  │
               └──────────────┬───────────────────┘
                              │
┌─────────────────────────────▼───────────────────────────────────┐
│                         Lumenark Hub                            │
│  ┌──────────────────┐  ┌──────────────────┐  ┌───────────────┐  │
│  │  HTTP API        │  │  Sync engine     │  │  Identity     │  │
│  │  (shares,        │  │  (change log,    │  │  (device key  │  │
│  │   projects)      │  │   cursors,       │  │   verification,│  │
│  │                  │  │   conflicts)     │  │   pairing)    │  │
│  └────────┬─────────┘  └────────┬─────────┘  └──────┬────────┘  │
│           └─────────────────────┼───────────────────┘           │
│  ┌─────────────────────────────▼─────────────────────────────┐  │
│  │              Web gallery (browser frontend)               │  │
│  │  grid + detail views, comment threads, ratings,           │  │
│  │  color tags, display-name prompt, permission enforcement  │  │
│  └─────────────────────────────┬─────────────────────────────┘  │
│  ┌─────────────────────────────▼─────────────────────────────┐  │
│  │  Rendition pipeline (web-sized images, generated + cached)│  │
│  └─────────────────────────────┬─────────────────────────────┘  │
└────────────────────────────────┼─────────────────────────────────┘
               ┌─────────────────┼──────────────────┐
               ▼                 ▼                  ▼
        ┌─────────────┐  ┌──────────────┐  ┌─────────────────┐
        │ PostgreSQL  │  │ Rendition    │  │ Audit log       │
        │ (state,     │  │ storage      │  │ (attributed     │
        │  change log)│  │ (filesystem  │  │  changes)       │
        │             │  │  or S3, OQ-3)│  │                 │
        └─────────────┘  └──────────────┘  └─────────────────┘

┌──────────────────────────┐
│  Guest browser           │
│  (share link, no key)    │───HTTPS───▶ Web gallery (permission tier enforced)
└──────────────────────────┘
```

## Components

| Component | Responsibility | Notes |
|---|---|---|
| **HTTP API server** | Authenticated endpoints for shares, projects, and sync; serves the web gallery. | Rust (tokio) with axum (M1); gallery server-rendered with maud (M2, ADR-009). |
| **Identity module** | Device key verification, owner enrollment, device pairing, key revocation. | Public keys only; private keys never leave the device (ADR-005). |
| **Share manager** | Share creation, permission tiers, expiration, revocation, share link tokens. | Enforced server-side on every request. |
| **Sync engine** | Change log, sync cursors, pull/push, conflict detection and resolution requests. | Change records with stable IDs, revisions, tombstones (ADR-006). |
| **Rendition pipeline** | Stores and serves web-sized renditions (default max. 2048 px, JPEG/WebP) uploaded pre-rendered by the Lumenark app. | Originals never reach the Hub (ADR-010); filesystem storage behind the `RenditionStore` trait (`lumenark-hub-storage`). |
| **Web gallery frontend** | Browser UI for guests: grid/detail views, comments, ratings, color tags, display-name prompt. | Server-rendered Rust templates (maud, ADR-009); no node toolchain. |
| **PostgreSQL** | System of record on the server: users/keys, shares, projects, photos, change log, cursors, audit log. | ADR-004. |

## Deployment

Two supported installation modes (ADR-004):

1. **podman container** — a published image plus a `podman-compose` (or Quadlet) setup that
   runs Hub and PostgreSQL together.
2. **Bare metal** — install the Hub binary and PostgreSQL directly on the host (Linux,
   macOS, Windows where supported); systemd/Launchd/Windows service units provided.

TLS is required for all non-localhost connections (SEC-01); deployment docs SHALL include
reverse-proxy (e.g. Caddy/nginx) examples with automatic certificates.

## Data model (overview)

| Entity | Key contents |
|---|---|
| `device_keys` | Public key, owner user reference, pairing state, revocation state. |
| `users` | Owner/collaborator identity (derived from device keys), display name. |
| `shares` | Scope (folder/project/collection), permission tier, expiration, token hash, revocation. |
| `projects` | Collaborative project definition, owner, original-file-sync opt-in flag. |
| `project_members` | Collaborator device keys per project. |
| `photos` | Photo references per project/share, stable photo IDs. |
| `renditions` | Web-sized image variants (size, format, storage location, cache state). |
| `comments` | Stable comment IDs, author (device key or guest display name), body, UTC time, revision, tombstone. Guest comments merge into owner threads via the same model (ADR-007). |
| `ratings` / `color_labels` | Per-author annotations with revision; guest values never overwrite the owner's own without explicit adoption (ADR-007). |
| `change_records` | The append-ordered project change log: stable ID, record reference, revision, author, UTC timestamp, payload or tombstone. |
| `sync_cursors` | Per client (device key) per project position in the change log. |
| `conflicts` | Detected conflicts awaiting user resolution, with chosen outcome. |

The comment/rating/label model mirrors Lumenark's catalog and XMP merge semantics (stable
IDs, revisions, tombstones, deterministic precedence) so that Hub-synced data can be
merged back into Lumenark catalogs without ambiguity.

## Sync protocol overview

1. **Local-first write.** Every edit in a Lumenark app is committed to the local catalog
   first and queued as a change record.
2. **Push.** When the network is available, the client pushes queued change records,
   signed with its device key.
3. **Pull.** The client pulls change records newer than its sync cursor (or a baseline
   snapshot of the complete current state on first sync) and applies them to local storage.
4. **Conflict detection.** If a pushed record conflicts with a newer server-side change to
   the same record (the client had unsynced local edits), the Hub marks a conflict instead
   of silently merging.
5. **User confirmation.** The API returns the conflict to the Lumenark app, which asks the
   user — per record or for all conflicts at once — to choose: **overwrite server**,
   **stay out of sync**, or **load from server** (SYNC-05).
6. **Resolution.** The choice is applied, logged, and propagated as a change record to all
   other clients; for "stay out of sync" the record is flagged for re-presentation at the
   next sync attempt.

```
local edit ──▶ local storage ──▶ push ──▶ conflict? ──no──▶ applied on server ──▶ pull by others
                                   │
                                  yes
                                   ▼
                    API asks Lumenark user (one or all):
                    [overwrite server] [stay out of sync] [load from server]
                                   │
                                   ▼
                          applied + audit logged
```

## Relationship to the Lumenark desktop app

- The Lumenark UI exposes the **Share…** dialog (create/manage shares), **Hub connection
  settings** (server URL, device key pairing), **sync status**, and the **conflict
  resolution dialog**.
- Lumenark remains the editor and local system of record for the owner's catalog; the Hub
  never modifies original files and never requires a network connection for local work.
- API versioning (COMP-01) guarantees that a Lumenark app release documents which Hub
  releases it supports.
