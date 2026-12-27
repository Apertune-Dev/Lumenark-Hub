# Sync Spec

## Purpose

Offline-first synchronization of project changes between Lumenark applications through the
Hub: local storage first, change records with stable IDs and revisions, sync cursors, and
user-confirmed conflict resolution.

## Requirements

### Requirement: Offline-First Local Writes

All changes SHALL be written to local storage first. Sync with the Hub SHALL happen when
the network is available; working offline SHALL always be possible.

#### Scenario: Edit while offline
- **WHEN** a user edits a shared project while their device is offline
- **THEN** the change SHALL be committed to local storage and queued as a change record
- **THEN** the app SHALL remain fully usable

#### Scenario: Reconnect
- **WHEN** the device regains network connectivity
- **THEN** queued changes SHALL be pushed and newer server changes SHALL be pulled

### Requirement: Change Records

Changes SHALL be represented as change records with stable IDs, per-record revisions, UTC
timestamps, author identity, and deletion tombstones — aligned with Lumenark's comment and
XMP merge model.

#### Scenario: Delete a comment
- **WHEN** a user deletes a comment in a shared project
- **THEN** a tombstone change record SHALL be created with the comment's stable ID and an
  incremented revision
- **THEN** the tombstone SHALL propagate to all collaborators on sync

### Requirement: Push and Pull with Sync Cursors

Clients SHALL pull changes since their last sync cursor and push local changes; the Hub
SHALL store and order the project change log.

#### Scenario: Incremental sync
- **WHEN** a client syncs a project it has synced before
- **THEN** the Hub SHALL return only change records newer than the client's sync cursor
- **THEN** the client SHALL advance its cursor after applying them

#### Scenario: Interrupted sync
- **WHEN** a sync is interrupted (network loss, app restart)
- **THEN** neither local storage nor server state SHALL be corrupted
- **THEN** the next sync SHALL resume from the last consistent cursor

### Requirement: Conflict Detection

A conflict SHALL be detected when a client has unsynced local changes to a field of a
record AND the server holds a newer change to the same field of the same record since that
client's last sync. Concurrent changes to different fields of the same record, or to
different records, SHALL merge without user involvement.

#### Scenario: Offline edit meets newer server change
- **WHEN** a client pushes a change to a field that the server has a newer change for
  (newer than the client's last sync)
- **THEN** the Hub SHALL mark a conflict for that field instead of silently merging or
  overwriting

#### Scenario: Concurrent edits to different fields
- **WHEN** two clients concurrently change different fields of the same photo (for example
  one edits the caption, the other the rating)
- **THEN** both changes SHALL be applied without a conflict

### Requirement: User-Confirmed Conflict Resolution

On conflict, the API SHALL ask the Lumenark user to choose a resolution, applicable to one
conflicted record or to all conflicts at once:

1. **Overwrite server** — push the local version, replacing the server version;
2. **Stay out of sync** — keep the local changes locally and defer syncing that record;
3. **Load from server** — discard the local changes and take the server version.

The software SHALL NOT silently resolve a conflict.

#### Scenario: Resolve one conflict
- **WHEN** the user chooses "load from server" for one conflicted record
- **THEN** the local changes for that record SHALL be discarded and the server version
  applied to local storage

#### Scenario: Resolve all conflicts at once
- **WHEN** the user chooses "overwrite server" for all conflicts
- **THEN** the local versions SHALL replace the server versions for every conflicted record

#### Scenario: Stay out of sync
- **WHEN** the user chooses "stay out of sync" for a record
- **THEN** the local changes SHALL be kept locally, the record SHALL be flagged as
  conflicted, and the conflict SHALL be presented again at the next sync attempt

### Requirement: Resolution Audit

Every conflict resolution SHALL be recorded in the audit log with the author, timestamp,
record, and chosen outcome.

#### Scenario: Review resolutions
- **WHEN** an owner reviews the project's audit log
- **THEN** each conflict and its chosen resolution SHALL be listed

### Requirement: Sync Records and Deterministic Ordering

Sync SHALL operate on records with stable IDs: photos, comments, ratings, color labels,
keywords, metadata fields, and edit graphs. Every change record SHALL carry a per-record
revision and a UTC timestamp assigned by its author's device, and a globally unique change
ID. The Hub SHALL order change records deterministically (record, then revision, then
timestamp, then author key).

#### Scenario: Deterministic order across clients
- **WHEN** two clients apply the same change log
- **THEN** both SHALL arrive at the same ordered state regardless of arrival order

### Requirement: Idempotent Push

Retrying a push SHALL NOT duplicate change records; the Hub SHALL deduplicate on the
globally unique change ID.

#### Scenario: Retry after a lost response
- **WHEN** a client retries a push whose response was lost
- **THEN** the Hub SHALL NOT store duplicate change records

### Requirement: Baseline Sync

A client connecting to a project for the first time SHALL obtain the complete current
project state (a baseline snapshot) and an initial sync cursor, in addition to
incremental changes.

#### Scenario: New collaborator's first sync
- **WHEN** a collaborator syncs a project for the first time
- **THEN** the Hub SHALL provide the full current state and set their sync cursor

### Requirement: Resolutions Propagate

A conflict resolution SHALL itself be recorded as a change record and SHALL propagate to
all other clients on their next sync.

#### Scenario: Overwrite propagates
- **WHEN** a user resolves a conflict by overwriting the server version
- **THEN** every other collaborator SHALL receive the winning version on their next sync

### Requirement: Server Change Notifications

The Hub SHALL offer an authenticated notification stream on which it sends **hints**
that a project's change log has grown — the project id and the new head sequence
number, never change payloads. Clients SHALL treat hints as an acceleration to pull
immediately; pull with sync cursors SHALL remain the authoritative sync path and SHALL
behave identically whether or not any stream is open.

#### Scenario: Hint on append
- **WHEN** a change record is appended to a project's change log
- **AND** a collaborator of that project holds an open notification stream
- **THEN** the Hub SHALL send a hint with the project id and the new head seq on that
  stream without waiting for the collaborator to pull

#### Scenario: Head seq on connect
- **WHEN** a client opens a notification stream with a valid bearer key
- **THEN** the Hub SHALL send the current head seq of every project the key
  collaborates on, so a reconnecting client can compare against its cursor and pull if
  behind

#### Scenario: Non-collaborators are never notified
- **WHEN** a key is not a collaborator of a project
- **THEN** no hint for that project SHALL ever be sent on that key's stream, and the
  stream SHALL NOT reveal the project's existence

#### Scenario: Missed hints are harmless
- **WHEN** a hint is missed (stream down, client offline, hint lost)
- **THEN** the client's next regular pull SHALL still retrieve all missed changes
- **AND** notifications SHALL NOT be required for sync correctness

#### Scenario: Idle streams stay alive
- **WHEN** a notification stream is idle
- **THEN** the Hub SHALL send periodic heartbeat comments so intermediaries do not drop
  the connection
