# Collaboration Spec

## Purpose

Project-level collaboration: an owner shares a specific project with other Hub users so
that their Lumenark applications can edit it, with every change attributed and synced over
the network through the Hub.

## Requirements

### Requirement: Project Sharing with Specific Users

An owner SHALL be able to share a project with specific Hub users, identified by device
key, for collaboration.

#### Scenario: Invite a collaborator
- **WHEN** an owner shares a project with another user's device key
- **THEN** that user SHALL become a collaborator of the project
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

The owner SHALL be able to remove a collaborator from a project, effective immediately.
The removed collaborator's unsynced changes SHALL be rejected; changes they already
synced SHALL remain, attributed to them.

#### Scenario: Remove a collaborator
- **WHEN** the owner removes a collaborator from a project
- **THEN** that device key SHALL immediately lose access and its pending pushes SHALL be
  rejected
- **THEN** previously synced changes SHALL remain visible with the removed collaborator's
  attribution

### Requirement: Project Deletion

Deleting a project SHALL propagate as tombstone change records to all collaborators.
Local original files SHALL NOT be modified or deleted on any client.

#### Scenario: Owner deletes a project
- **WHEN** the owner deletes a collaborative project
- **THEN** collaborators SHALL receive the tombstone on their next sync
- **THEN** no client's original files SHALL be modified

### Requirement: Photo Deletion Notices

When a photo is deleted on one machine, the deletion SHALL propagate to collaborators as
a change record, but no machine SHALL delete another machine's files by command
(ADR-011). On receiving a photo deletion notice, a collaborator's application SHALL
delete its local edits and metadata for that photo — resetting it to the pristine
original — while keeping the photo in the project and keeping the file until its
collaboration file cache TTL expires.

#### Scenario: Owner deletes a photo on their machine
- **WHEN** the owner deletes a photo in a collaborative project
- **THEN** collaborators SHALL receive the deletion notice on their next sync
- **THEN** each collaborator's local edits and metadata for that photo SHALL be deleted
- **THEN** the photo SHALL remain in the collaborators' projects
- **THEN** no file SHALL be deleted on any machine by the notice

#### Scenario: Local file deletion stays local
- **WHEN** a user deletes a photo file on their own machine
- **THEN** other machines' copies of that file SHALL NOT be deleted

### Requirement: Collaboration File Cache TTL

Files received for collaboration SHALL be kept locally for a cache TTL that the owner
MAY configure per project, whose default is 1 day (ADR-011; OQ-8 decided 2026-12-27). At
TTL expiry the local file SHALL be deleted; the file SHALL remain re-fetchable on demand
from a machine that still holds it (see On-Demand File Requests). Expiration-based
deletion SHALL apply to collaboration files only — share expiration SHALL NOT delete
Hub-held renditions (sharing spec unchanged).

#### Scenario: Cache TTL expires
- **WHEN** a collaboration file's cache TTL passes on a machine
- **THEN** the local file SHALL be deleted
- **THEN** the photo's metadata and project membership SHALL be unaffected
- **THEN** the file SHALL be re-requestable later via the Hub

### Requirement: On-Demand File Requests

A machine SHALL be able to request a file it needs from the Hub, which SHALL fetch it
from a machine that holds it and deliver it to the requester (store-and-forward,
ADR-011). File bytes transit the Hub. File requests SHALL be authorized by project
membership: only project collaborators SHALL be able to create, fulfill, or download
file requests (OQ-8 decided 2026-12-27).

#### Scenario: Machine requests a file another machine holds
- **WHEN** a machine needs a file that another machine holds
- **THEN** it SHALL request the file from the Hub
- **THEN** the Hub SHALL fetch the file from a machine that holds it (when that machine
  is online) and deliver it to the requester

#### Scenario: No holder is online
- **WHEN** a machine requests a file and no machine holding it is online
- **THEN** the Hub SHALL queue the request
- **THEN** the Hub SHALL deliver the file when a machine holding it comes online and
  syncs (OQ-8 decided 2026-12-27)

#### Scenario: Non-collaborator requests a file
- **WHEN** a user who is not a project collaborator attempts to create or download a
  file request for that project
- **THEN** the Hub SHALL reject the request

### Requirement: Edit-Graph Version Compatibility

Sync of non-destructive edit graphs SHALL handle schema version differences between
Lumenark app versions. Incompatible versions SHALL be reported clearly rather than
silently dropped or corrupted.

#### Scenario: Newer app version edits a graph
- **WHEN** a collaborator on a newer Lumenark version syncs an edit graph with a newer
  schema version
- **THEN** clients on older versions SHALL report the incompatibility clearly and SHALL
  NOT corrupt their local data
