# Sync Spec Delta — Desktop Client Support

Delta for the `sync` domain. On archive, ADDED requirements merge into and
MODIFIED requirements replace text in
[`openspec/specs/sync/spec.md`](../../../../specs/sync/spec.md).
See the [change proposal](../../proposal.md), [design](../../design.md), and
[tasks](../../tasks.md).

## ADDED Requirements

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
- **WHEN** the Hub accepts a photo deletion while `propagate_file_deletion` is `true`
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
