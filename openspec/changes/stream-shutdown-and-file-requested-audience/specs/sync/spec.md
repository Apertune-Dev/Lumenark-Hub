# Sync Spec Delta — Stream Shutdown & file_requested Audience

Delta for the `sync` domain. On archive, ADDED requirements merge into,
MODIFIED requirements replace text in, and REMOVED requirements are deleted
from [`openspec/specs/sync/spec.md`](../../../../specs/sync/spec.md).
See the [change proposal](../../proposal.md), [design](../../design.md), and
[tasks](../../tasks.md).

## MODIFIED Requirements

### Requirement: Server Change Notifications

The Hub SHALL offer an authenticated notification stream on which it sends **hints**
that a project's change log has grown — the project id and the new head sequence
number, never change payloads. Clients SHALL treat hints as an acceleration to pull
immediately; pull with sync cursors SHALL remain the authoritative sync path and SHALL
behave identically whether or not any stream is open. An open stream SHALL NOT hold a
database connection for its lifetime: the Hub SHALL acquire and release pool
connections around each database touch (connect heads, hints, heartbeat refreshes),
so open streams within the per-key cap SHALL NOT exhaust the connection pool or block
API requests. When the Hub shuts down (SIGINT/SIGTERM), it SHALL end every open
notification stream without waiting for clients to disconnect, so that graceful
shutdown completes and the process exits promptly; clients SHALL observe the end of
the stream.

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

#### Scenario: Shutdown ends open streams
- **WHEN** the Hub receives a shutdown signal (SIGINT or SIGTERM) while notification
  streams are open
- **THEN** the Hub SHALL end every open stream without waiting for clients to
  disconnect
- **AND** each client SHALL observe the end of its stream
- **AND** the process SHALL exit promptly once in-flight non-stream requests drain

### Requirement: Targeted Event Notifications

Beyond change-log growth hints (Server Change Notifications), the Hub SHALL send
targeted hint events on the same authenticated stream. Hints SHALL carry no content;
pull SHALL remain authoritative. Audiences SHALL be enforced per event: `file_requested`
(`{"project_id","request_id"}`) SHALL reach project members with `edit` except the
API key that created the request — the requester's other keys (same user) SHALL be
notified; `file_ready` (`{"project_id","request_id"}`) SHALL reach only the
requester; `membership` (`{"project_id"}`) SHALL reach the member who was added,
removed, left, or changed role; `feedback` (`{"share_id"}`) SHALL reach only the
owner of the share.

#### Scenario: File requested
- **WHEN** a member creates a file request with API key A
- **THEN** members with `edit` other than key A SHALL receive a `file_requested`
  hint — including the requester's other keys (same user, different key)
- **AND** the stream of key A SHALL NOT receive it

#### Scenario: File ready
- **WHEN** a file request is fulfilled
- **THEN** only the requester SHALL receive a `file_ready` hint

#### Scenario: Membership changed
- **WHEN** a member is added, removed, leaves, or changes role
- **THEN** that member SHALL receive a `membership` hint

#### Scenario: Gallery feedback
- **WHEN** a guest contributes to a share
- **THEN** only the share's owner SHALL receive a `feedback` hint
