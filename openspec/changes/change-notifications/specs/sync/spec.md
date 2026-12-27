# Sync Spec Delta — Change Notifications

Delta for the `sync` domain. On archive, the ADDED requirement merges into
[`openspec/specs/sync/spec.md`](../../../../specs/sync/spec.md).
See the [change proposal](../../proposal.md) and [design](../../design.md).

## ADDED Requirements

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
