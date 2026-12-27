# M4: Collaboration & Sync — Proposal

## Why

M1–M3.5 deliver the Hub as a web gallery and share-link server with bearer API key
authentication (ADR-012). The next milestone turns the Hub into a **collaboration
server**: an owner shares a specific project with other Hub users so their Lumenark
applications can edit it, with every change attributed, ordered deterministically, and
synced over the network through the Hub — offline-first, with field-level conflict
detection and Hub-relayed file transfer (ADR-011).

This proposal covers the **Hub-side** of M4. The Lumenark desktop application side
(local-first write queue, sync client, cache enforcement, dialogs) is developed in the
Lumenark repository under its own OpenSpec process; this proposal defines the contract
the Hub exposes for it.

## What Changes

### Decided open questions (owner answers, 2026-12-27)

- **OQ-1 — original-file sync between collaborators: opt-in, default off.** Bulk
  original-file sync exists as a per-project setting (`original_sync_enabled`, default
  `false`); the owner enables it per project. On-demand single-file fetch via the Hub
  (ADR-011) covers occasional needs and is independent of this setting.
- **OQ-8 — collaboration file-request details** (baseline: ADR-011):
  - **Authorization:** file requests are for **project collaborators only** (membership
    checked on every file-request endpoint).
  - **Cache TTL:** **configurable per project**, default **1 day** (86400 s); the owner
    sets it when sharing (`file_cache_ttl_seconds`). Enforcement is client-side; the Hub
    stores and exposes the setting.
  - **No holder online:** the Hub **queues the request** (store-and-forward) and delivers
    it when a machine holding the file comes online and syncs.
  - **After TTL expiry:** the **project entry stays**; the file is a re-fetchable cache
    (a new on-demand request fetches it again from a holder).

These answers are recorded in `docs/requirements.md` §7 and remove OQ-1/OQ-8 from the
roadmap's open-decisions table.

### Hub-side scope (this repository)

1. **Collaborative projects** — a `projects` resource owned by a user; project settings
   (`original_sync_enabled`, `file_cache_ttl_seconds`); project deletion propagates as
   tombstone change records (collaboration spec).
2. **Invitations** — owner creates single-use, short-lived **invite codes** (same
   pattern as pairing codes, ADR-004); another user's device key redeems one to become a
   collaborator. Membership is per device key (collaboration spec: "identified by device
   key", removal revokes "that device key").
3. **Display names** — `users.display_name` (new, append-only `ALTER TABLE`) plus an
   endpoint to set one's own; change records snapshot the author's display name at write
   time so attribution survives later renames and key revocation (collaboration spec:
   attribution by "device key and display name").
4. **Change log** — append-only `project_changes` records: globally unique client-
   generated change ID (idempotent push dedup), Hub-assigned per-project sequence
   (cursor + delivery order), stable record ID, record type, optional field, per-record
   revision, author device UTC timestamp, author key ID + display-name snapshot,
   opaque versioned JSON payload, tombstone flag, edit-graph schema version.
5. **Sync endpoints** — push (batch, idempotent, with `base_cursor`), pull
   (`since=<cursor>`), baseline snapshot (full log + initial cursor for first sync).
6. **Field-level conflict detection** — on push, the Hub compares each incoming change
   against server changes to the same (record, field) since the client's `base_cursor`;
   conflicts are **detected and reported** (per-change results in the push response);
   conflicting changes are not silently merged or overwritten. **Resolution** (user
   dialog: overwrite server / stay out of sync / load from server, one or all) is **M5**
   scope; M4 defines the detection contract only.
7. **Collaborator removal** — owner removes a device key, effective immediately; pending
   pushes from that key are rejected; already-synced changes remain attributed.
8. **File requests (store-and-forward, ADR-011 + OQ-8 answers)** — a collaborator
   requests a file (by stable record ID); the Hub queues the request; the pull response
   informs syncing collaborators of pending requests; any collaborator holding the file
   uploads it to the Hub relay; the requester downloads it on a later request; the Hub
   deletes the relay copy after delivery. Collaborators-only authorization on every
   endpoint.
9. **Photo deletion notices** — propagated as ordinary change records (tombstones); the
   Hub stores and propagates them. The client-side reaction (wipe local edits/metadata,
   keep photo in project, keep file until cache TTL — ADR-011) is Lumenark-repo scope.

### Lumenark-side scope (Lumenark repository — excluded here)

Local-first writes and the offline queue; the sync client (cursors, push/pull, baseline
fold); cache-TTL enforcement and edit-wiping on deletion notices; fulfilling file
requests from local caches; transferring renditions/originals; the conflict dialog (M5);
edit-graph schema negotiation UX. The Hub contract in `design.md` is written so the
Lumenark repo can implement against it.

### Spec deltas applied with this proposal

- `collaboration/spec.md` — "Web-Sized Renditions for Collaborators": OQ-1 parenthetical
  updated to the decided answer (opt-in per project, default off).
- `collaboration/spec.md` — "Collaboration File Cache TTL": TTL is per-project
  configurable, default 1 day (OQ-8).
- `collaboration/spec.md` — "On-Demand File Requests": add collaborators-only
  authorization and the queue-until-holder-online scenario (OQ-8); entry-stays behavior
  is already covered by the cache-TTL scenarios.

## Open Points for Owner Review

Recommendations are in `design.md`; each is flagged there and summarized here. Owner
veto or confirmation is requested on:

1. **Invitation mechanism** — invite codes (recommended, pairing-code pattern) vs direct
   add by key ID shared out-of-band.
2. **Payload opacity** — the Hub treats change payloads as opaque versioned JSON and
   does not validate Lumenark-internal structures (recommended); baseline snapshot =
   full change log folded client-side, with Hub-side log compaction deferred as a future
   optimization.
3. **Ordering** — Hub-assigned sequence for cursors/delivery + spec-mandated
   deterministic sort keys (record, revision, timestamp, author key) carried on each
   record for client application order (recommended).
4. **Conflict detection contract** — push returns per-change accepted/conflict results;
   conflicting changes are not stored (client keeps them locally until M5 resolution).
5. **Display-name model** — new `users.display_name` + self-service endpoint; snapshot
   onto change records at write time.
6. **File relay storage & limits** — filesystem relay via the existing storage trait
   (`relay/` prefix), relay copy deleted after delivery; configurable
   `HUB_MAX_FILE_RELAY_BYTES` size limit (originals are large — default proposed in
   design); pending-request expiry housekeeping.
7. **M4 slice sizing** — five apply slices proposed in `tasks.md` (schema → projects &
   invitations → sync → file requests → journey/docs/archive), each an independently
   green PR like M3/M3.5.

## Scope (non-goals for M4)

- Conflict **resolution** flows and the user dialog (M5).
- Hub-side payload validation or understanding of Lumenark edit graphs.
- Log compaction / server-side state folding (deferred; baseline = full log).
- Web-UI collaboration features (gallery/shares unchanged; M4 is API-only).
- TLS termination, packaging, backup/restore (M6).
- Any Lumenark desktop application code (Lumenark repository).
