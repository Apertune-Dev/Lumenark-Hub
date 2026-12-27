# Sync Spec Delta — Push Serialization & Stream Connections

Delta for the `sync` domain. On archive, ADDED requirements merge into,
MODIFIED requirements replace text in, and REMOVED requirements are deleted from
[`openspec/specs/sync/spec.md`](../../../../specs/sync/spec.md).
See the [change proposal](../../proposal.md), [design](../../design.md), and
[tasks](../../tasks.md).

## ADDED Requirements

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

## MODIFIED Requirements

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
