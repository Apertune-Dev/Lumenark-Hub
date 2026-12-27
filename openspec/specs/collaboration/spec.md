# Collaboration Spec

## Purpose

Project-level collaboration: an owner shares a specific project with other Hub users so
that their Lumenark applications can edit it, with every change attributed and synced over
the network through the Hub.

## Requirements

### Requirement: Project Sharing with Specific Users

An owner SHALL be able to share a project with specific people for collaboration,
invited by invitation code. An invitee without a Hub identity SHALL join through the
invitation join flow (identity spec, Project Invitation Join) and SHALL receive the
role the code grants; an invitee who already holds a key SHALL redeem the code with
that key. Only invited users SHALL be able to sync or edit the project.

#### Scenario: Invite a collaborator
- **WHEN** an owner creates an invitation code for a project with a role
- **THEN** the invitee SHALL become a collaborator of the project with that role,
  either by joining with a new identity or by redeeming with an existing key
- **THEN** only invited users SHALL be able to sync or edit the project

#### Scenario: Uninvited user
- **WHEN** a user who was not invited attempts to access the project
- **THEN** the Hub SHALL reject the request

### Requirement: Collaborator Editing

Collaborators SHALL be able to edit shared project data from their Lumenark applications:
metadata, comments, ratings, color labels, keywords, and non-destructive edit graphs.

#### Scenario: Collaborator edits metadata
- **WHEN** a collaborator edits a shared photo's caption, rating, or color label in their
  Lumenark app
- **THEN** the change SHALL be written to local storage first and queued for sync
- **THEN** on sync, the change SHALL be propagated through the Hub to the owner and all
  other collaborators

### Requirement: Attribution of Changes

Every change SHALL be attributed to its author (device key and display name) and
timestamped in UTC.

#### Scenario: Inspect a change
- **WHEN** any project member views a comment, rating, label, or edit
- **THEN** its author and UTC timestamp SHALL be visible

### Requirement: Web-Sized Renditions for Collaborators

Collaborators SHALL receive web-sized renditions of shared photos. Original files SHALL
NOT be transferred unless the owner explicitly enables original-file sync for that project
(OQ-1 decided 2026-12-27: opt-in per project, default off).

#### Scenario: Collaborator opens a shared photo
- **WHEN** a collaborator's Lumenark app syncs the project
- **THEN** web-sized renditions SHALL be available for viewing
- **THEN** original files SHALL NOT be transferred while original-file sync is disabled

### Requirement: Change Propagation

The Hub SHALL propagate changes to all collaborators of the project when they sync.

#### Scenario: Two collaborators sync
- **WHEN** collaborator A syncs an edit and collaborator B later syncs
- **THEN** collaborator B SHALL receive A's change and apply it to local storage

### Requirement: Collaborator Removal

The owner SHALL be able to remove a collaborator from a project, effective
immediately, for the whole user — all of that user's device keys. The removed
collaborator's unsynced changes SHALL be rejected; changes they already synced SHALL
remain, attributed to them. The membership SHALL be kept as an ended-membership
record. A removed person who is invited again SHALL regain normal access.

#### Scenario: Remove a collaborator
- **WHEN** the owner removes a collaborator from a project
- **THEN** all of that user's device keys SHALL immediately lose access and their
  pending pushes SHALL be rejected
- **THEN** previously synced changes SHALL remain visible with the removed
  collaborator's attribution
- **AND** an ended-membership record SHALL remain

### Requirement: Project Deletion

Deleting a project SHALL propagate as tombstone change records to all collaborators.
Local original files SHALL NOT be modified or deleted on any client.

#### Scenario: Owner deletes a project
- **WHEN** the owner deletes a collaborative project
- **THEN** collaborators SHALL receive the tombstone on their next sync
- **THEN** no client's original files SHALL be modified

### Requirement: Photo Deletion Notices

When a photo is deleted on one machine, the deletion SHALL propagate to
collaborators as a change record. On receiving a photo deletion notice, a
collaborator's application SHALL delete its local edits and metadata for that photo —
resetting it to the pristine original — while keeping the photo in the project.
Received files SHALL be kept without a time limit (Collaboration File Retention).
Only when the project's `propagate_file_deletion` setting is on AND the accepted
change carries the Hub-stamped `delete_files` flag (sync spec, Deletion File
Propagation Stamps) SHALL a collaborator's application delete the file it received
for that photo; a member who added the photo SHALL always keep their own original.
Deleting only the local file, without removing the photo from the project, SHALL
never be sent to other machines.

#### Scenario: Owner deletes a photo on their machine
- **WHEN** the owner deletes a photo in a collaborative project
- **THEN** collaborators SHALL receive the deletion notice on their next sync
- **THEN** each collaborator's local edits and metadata for that photo SHALL be deleted
- **THEN** the photo SHALL remain in the collaborators' projects
- **AND** no file SHALL be deleted on any machine unless the Hub-stamped
  `delete_files` flag is set on the accepted change

#### Scenario: Local file deletion stays local
- **WHEN** a user deletes a photo file on their own machine without removing the
  photo from the project
- **THEN** no deletion SHALL be sent and other machines' copies SHALL NOT be deleted

### Requirement: On-Demand File Requests

A machine SHALL be able to request a file it needs from the Hub, which SHALL fetch it
from a machine that holds it and deliver it to the requester (store-and-forward,
ADR-011). File bytes transit the Hub. File requests SHALL be authorized by project
membership and role: only project members SHALL be able to create and download file
requests, and only members with `edit` SHALL be able to fulfill them by uploading.
The first upload for a file request SHALL win; later uploads SHALL be rejected with
`409`.

#### Scenario: Machine requests a file another machine holds
- **WHEN** a machine needs a file that another machine holds
- **THEN** it SHALL request the file from the Hub
- **THEN** the Hub SHALL fetch the file from a machine that holds it (when that machine
  is online) and deliver it to the requester

#### Scenario: No holder is online
- **WHEN** a machine requests a file and no machine holding it is online
- **THEN** the Hub SHALL queue the request
- **THEN** the Hub SHALL deliver the file when a machine holding it comes online and
  syncs

#### Scenario: Member without edit fulfills a request
- **WHEN** a member whose role is `view` or `comment+rate` attempts to upload a file
  for a file request
- **THEN** the Hub SHALL reject the upload

#### Scenario: Second upload for one request
- **WHEN** a file request already has an uploaded file and another upload arrives
- **THEN** the Hub SHALL reject the later upload with `409`

### Requirement: Edit-Graph Version Compatibility

Sync of non-destructive edit graphs SHALL handle schema version differences between
Lumenark app versions. Incompatible versions SHALL be reported clearly rather than
silently dropped or corrupted.

#### Scenario: Newer app version edits a graph
- **WHEN** a collaborator on a newer Lumenark version syncs an edit graph with a newer
  schema version
- **THEN** clients on older versions SHALL report the incompatibility clearly and SHALL
  NOT corrupt their local data

### Requirement: Member Roles

Every project membership and invitation code SHALL carry a role: `view`,
`comment+rate`, or `edit`. The project owner always has all rights. `view` members
MAY pull, snapshot, receive events, and request and download files. `comment+rate`
members MAY additionally push `comment`, `rating`, and `color_tag` changes.
`edit` members MAY additionally push `photo` (including deleting photos), `keyword`,
`metadata_field`, `edit_graph`, and `project` changes, and upload requested files.
The owner SHALL be able to change a member's role for the whole user; invite codes
SHALL carry the role they grant.

#### Scenario: Member acts within their role
- **WHEN** a `comment+rate` member pushes a rating
- **THEN** the Hub SHALL accept it

#### Scenario: Member acts above their role
- **WHEN** a `view` or `comment+rate` member pushes a `photo` change, including a
  photo deletion
- **THEN** the Hub SHALL refuse that change with a per-change `forbidden` result

### Requirement: Member Leaves Project

A project member SHALL be able to leave a project; the owner SHALL NOT leave (owner
access comes from ownership). Leaving and removal SHALL keep a record of the ended
membership instead of deleting it, so the Hub can distinguish former members from
strangers.

#### Scenario: Member leaves
- **WHEN** a member leaves a project
- **THEN** all of that user's keys SHALL immediately lose access to the project
- **AND** an ended-membership record SHALL remain

#### Scenario: Owner attempts to leave
- **WHEN** the project owner requests to leave their own project
- **THEN** the Hub SHALL reject the request with `400`

### Requirement: Collaboration File Retention

Files that members received for collaboration SHALL be kept on their computers
without a time limit; the Hub SHALL NOT require their deletion after any TTL. The
former per-project `file_cache_ttl_seconds` setting SHALL be deprecated: the Hub
SHALL still accept it in requests, ignore it, and always return `null`. The Hub's own
relay copies SHALL remain subject to their existing request TTL.

#### Scenario: Received file ages past the old default TTL
- **WHEN** a member's received file is older than one day
- **THEN** the client SHALL keep the file and the Hub SHALL NOT instruct its deletion

### Requirement: Project File Deletion Setting

Each project SHALL have a `propagate_file_deletion` setting, default `false`, that
only the project owner can change and whose changes SHALL be audit-logged. When it is
`false`, a photo deletion notice SHALL NOT delete files on any other computer. When
it is `true`, a photo deleted by a member with `edit` SHALL also be deleted from the
computers of the other members — but only for files they received from others; a
member who added a photo SHALL keep their own original. The Hub SHALL decide this
when it accepts the change, not the client.

#### Scenario: Setting off (default)
- **WHEN** a member deletes a photo while `propagate_file_deletion` is `false`
- **THEN** no file SHALL be deleted on any other computer

#### Scenario: Setting on
- **WHEN** a member with `edit` deletes a photo while `propagate_file_deletion` is
  `true`
- **THEN** other members' clients SHALL delete the file they received for that photo
- **AND** a member who added the photo SHALL keep their own original file

#### Scenario: Only the owner changes the setting
- **WHEN** a non-owner member attempts to change `propagate_file_deletion`
- **THEN** the Hub SHALL reject the change
