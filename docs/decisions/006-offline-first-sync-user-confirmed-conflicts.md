# ADR-006: Offline-first sync with user-confirmed conflict resolution

- **Status:** Accepted
- **Deciders:** Project owner
- **Date:** 2026-12-26

## Context

Collaborators edit shared projects from their own Lumenark apps, sometimes without a
network connection. All changes must reach local storage and sync over the network when
possible. When someone edited offline while newer changes happened on the server, silently
picking a winner would destroy someone's work.

## Decision

- **Offline-first:** every change is written to local storage first and queued; sync with
  the Hub happens when the network is available. Local work never depends on the network.
- Changes are **change records** with stable IDs, per-record revisions, UTC timestamps,
  author identity, and deletion tombstones — aligned with Lumenark's comment/XMP merge
  model (stable IDs, revisions, tombstones, deterministic precedence).
- Clients **pull** changes since their sync cursor and **push** local changes; the Hub
  stores and orders the project change log.
- A **conflict** exists when a client has unsynced local changes to a record AND the server
  holds newer changes to the same record since that client's last sync.
- On conflict, the API **asks the Lumenark user** to choose a resolution — applicable to
  **one conflict or all conflicts at once**:
  1. **Overwrite server** — the local version replaces the server version;
  2. **Stay out of sync** — local changes are kept locally and that record's sync is
     deferred (flagged and presented again at the next sync attempt);
  3. **Load from server** — local changes are discarded and the server version is taken.
- The software **never silently resolves a conflict**. Every resolution is recorded in the
  audit log.

## Consequences

- Sync is change-based, not real-time co-editing; simultaneous live editing of one photo is
  out of scope for the initial release.
- The Lumenark app must implement the conflict resolution dialog; this is a coordinated
  Lumenark-side change (see `docs/roadmap.md` known gaps).
- "Stay out of sync" can leave a record divergent indefinitely; the flagging and
  re-presentation rule keeps it visible until resolved.
