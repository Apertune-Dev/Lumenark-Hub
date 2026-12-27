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
different records, SHALL merge without user involvement. The conflict check SHALL run
inside the same locked transaction as the insert (Serialized Project Pushes), so two
simultaneous pushes of the same record and field SHALL NOT both be accepted.

#### Scenario: Offline edit meets newer server change
- **WHEN** a client pushes a change to a field that the server has a newer change for
  (newer than the client's last sync)
- **THEN** the Hub SHALL mark a conflict for that field instead of silently merging or
  overwriting

#### Scenario: Concurrent edits to different fields
- **WHEN** two clients concurrently change different fields of the same photo (for example
  one edits the caption, the other the rating)
- **THEN** both changes SHALL be applied without a conflict

#### Scenario: Simultaneous pushes of the same field
- **WHEN** two pushes of the same record and field overlap in time
- **THEN** exactly one SHALL be accepted and the other SHALL be marked a conflict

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
behave identically whether or not any stream is open. An open stream SHALL NOT hold a
database connection for its lifetime: the Hub SHALL acquire and release pool
connections around each database touch (connect heads, hints, heartbeat refreshes),
so open streams within the per-key cap SHALL NOT exhaust the connection pool or block
API requests.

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

#### Scenario: Many open streams do not exhaust the pool
- **WHEN** more notification streams are open than the pool has connections
- **THEN** API requests SHALL still be served
- **AND** hints SHALL still reach every open stream

### Requirement: Role-Checked Pushes

The Hub SHALL check the pusher's project role when it accepts each pushed change, not
when the change was made offline. A change whose record type the role does not allow
SHALL receive the per-change result `{"status":"forbidden","id":…}`; other changes
in the same batch SHALL still be processed. Roles SHALL follow the collaboration
spec's Member Roles capability map.

#### Scenario: Mixed batch
- **WHEN** a `comment+rate` member pushes a batch containing a `rating` and a
  `keyword` change
- **THEN** the `rating` SHALL be accepted and the `keyword` SHALL receive a
  per-change `forbidden` result

#### Scenario: Role lowered between edit and push
- **WHEN** a member edited offline while having `edit` and their role was lowered
  before they push
- **THEN** the Hub SHALL refuse the now-disallowed changes at push time

### Requirement: Push Size Limit

The Hub SHALL accept push requests up to a configurable maximum body size (default
32 MiB) so that large edit graphs with painted masks sync. A push above the limit
SHALL be rejected with `413` and an error code `too_large` whose message states the
limit.

#### Scenario: Push within the limit
- **WHEN** a client pushes a change batch smaller than the limit (for example 20 MiB)
- **THEN** the Hub SHALL process it normally

#### Scenario: Push above the limit
- **WHEN** a client pushes a body larger than the configured limit
- **THEN** the Hub SHALL reject it with `413 too_large` stating the limit in the
  message

### Requirement: Deletion File Propagation Stamps

When the Hub accepts a `photo` tombstone change, it SHALL stamp the stored change
with a `delete_files` flag set to the project's `propagate_file_deletion` value at
that moment. Any `delete_files` value sent by a client SHALL be ignored. The flag
SHALL be returned in pull and snapshot responses; all other record types and all
pre-existing changes SHALL have `false`. Changing the setting later SHALL NOT alter
previously accepted changes. The flag applies only to files a member received from
others — a member who added a photo keeps their own original; the client enforces
this.

#### Scenario: Setting off at accept time
- **WHEN** the Hub accepts a photo deletion while `propagate_file_deletion` is
  `false`
- **THEN** the stored change SHALL carry `delete_files: false`

#### Scenario: Setting on at accept time
- **WHEN** the Hub accepts a photo deletion while `propagate_file_deletion` is
  `true`
- **THEN** the stored change SHALL carry `delete_files: true` and clients SHALL
  receive it in pull and snapshot

#### Scenario: Setting changed later
- **WHEN** the owner turns the setting on or off after changes were accepted
- **THEN** earlier changes SHALL keep their original `delete_files` values

#### Scenario: Client sends a value
- **WHEN** a push includes a `delete_files` value
- **THEN** the Hub SHALL ignore it and stamp its own value

### Requirement: Membership-Ended Answers

After access to a project has ended — the member was removed, left, or the project
was deleted — requests to that project from the former member SHALL receive `403`
with the code `membership_ended` instead of `404`. People who were never members
SHALL still receive `404`, so the existence of a project does not leak. If the person
is invited again, normal answers SHALL return. Only a `membership_ended` answer SHALL
tell a client that access has ended and authorize it to offer deleting the files it
received; `401`, `404`, timeouts, or missing events SHALL never be taken as a reason
to delete files. The Hub SHALL never require a former member to delete files.

#### Scenario: Removed member requests the project
- **WHEN** a removed member requests a project they formerly accessed
- **THEN** the Hub SHALL answer `403` with code `membership_ended`

#### Scenario: Stranger requests the project
- **WHEN** a user who was never a member requests the project
- **THEN** the Hub SHALL answer `404`

#### Scenario: Re-invited member
- **WHEN** a former member is invited again
- **THEN** normal project answers SHALL return

### Requirement: Targeted Event Notifications

Beyond change-log growth hints (Server Change Notifications), the Hub SHALL send
targeted hint events on the same authenticated stream. Hints SHALL carry no content;
pull SHALL remain authoritative. Audiences SHALL be enforced per event: `file_requested`
(`{"project_id","request_id"}`) SHALL reach project members with `edit` except the
requester; `file_ready` (`{"project_id","request_id"}`) SHALL reach only the
requester; `membership` (`{"project_id"}`) SHALL reach the member who was added,
removed, left, or changed role; `feedback` (`{"share_id"}`) SHALL reach only the
owner of the share.

#### Scenario: File requested
- **WHEN** a member creates a file request
- **THEN** members with `edit` other than the requester SHALL receive a
  `file_requested` hint, and the requester SHALL NOT

#### Scenario: File ready
- **WHEN** a file request is fulfilled
- **THEN** only the requester SHALL receive a `file_ready` hint

#### Scenario: Membership changed
- **WHEN** a member is added, removed, leaves, or changes role
- **THEN** that member SHALL receive a `membership` hint

#### Scenario: Gallery feedback
- **WHEN** a guest contributes to a share
- **THEN** only the share's owner SHALL receive a `feedback` hint

### Requirement: Serialized Project Pushes

All writers to a project's change log SHALL serialize on that project: the Hub
SHALL lock the project row (`SELECT … FOR UPDATE`) at the start of the write
transaction, before any conflict check or insert, and hold the lock until
commit. Change sequence numbers SHALL be assigned in the same order as
transactions commit, so a pull SHALL never observe a higher sequence number
while a lower one is still uncommitted. Project deletion SHALL take the same
lock before writing its tombstone.

#### Scenario: Two simultaneous pushes
- **WHEN** two pushes to the same project overlap in time
- **THEN** one SHALL complete before the other begins its conflict check
- **AND** their sequence numbers SHALL commit in assignment order

#### Scenario: Pull during overlapping pushes
- **WHEN** a client pulls while several pushes to the project are in flight
- **THEN** every accepted change SHALL be reachable by advancing the cursor
- **AND** no accepted change SHALL be skipped because a higher sequence number
  committed first

#### Scenario: Deletion overlaps a push
- **WHEN** a project deletion and a push to that project overlap
- **THEN** they SHALL serialize on the project lock
- **AND** the tombstone SHALL be ordered consistently with the pushed changes
