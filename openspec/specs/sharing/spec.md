# Sharing Spec

## Purpose

Creation and management of shares from the Lumenark UI: a folder, project, or collection
shared through an unguessable link, with exactly one permission tier and an expiration
date, both chosen by the owner.

## Requirements

### Requirement: Share Creation from the Lumenark UI

An authenticated Lumenark user SHALL be able to create a share for a folder, project, or
collection from the Lumenark UI. Creating a share SHALL upload web-sized renditions of the
included photos to the Hub.

#### Scenario: Share a collection
- **WHEN** an owner selects a folder, project, or collection in the Lumenark UI and
  chooses Share
- **THEN** the app SHALL let the owner pick a permission tier and an expiration date
- **THEN** the Hub SHALL create the share and return its share link
- **THEN** web-sized renditions of the included photos SHALL be uploaded to the Hub

### Requirement: Permission Tiers

Each share SHALL have exactly one permission tier:

| Tier | Permissions |
|---|---|
| `read` | View web-sized images and metadata only |
| `comment` | `read` + post comments |
| `comment+rate` | `comment` + assign star ratings and color tags |

#### Scenario: Owner picks a tier
- **WHEN** an owner creates or edits a share
- **THEN** exactly one of the three tiers SHALL be assigned

#### Scenario: Tier limits contributions
- **WHEN** a guest contributes under a share's tier
- **THEN** only the actions listed for that tier SHALL be accepted (see web-gallery spec,
  server-side enforcement)

### Requirement: Expiration Date

Each share SHALL have an expiration date-time (UTC) set by the owner. At or after that
instant, the share SHALL deny all access until the owner extends it. (OQ-5 decided
2026-12-27: expiration is mandatory; there is no "never expires" option.)

#### Scenario: Share reaches its expiration
- **WHEN** the current time reaches a share's expiration date-time
- **THEN** all access through that share SHALL be denied
- **THEN** the owner SHALL be able to extend the expiration and restore access

### Requirement: Unguessable Share Links

The Hub SHALL generate share links whose tokens have at least 128 bits of entropy.

#### Scenario: Create a share link
- **WHEN** a share is created
- **THEN** the Hub SHALL generate a high-entropy token and return the share link
- **THEN** only the token hash SHALL be stored server-side

### Requirement: Share Management

The owner SHALL be able to list active shares (with scope, tier, expiration, and
contribution counts), revoke a share, change its tier, or change its expiration at any
time; changes SHALL take effect immediately.

#### Scenario: Revoke a share
- **WHEN** the owner revokes a share from the Lumenark UI
- **THEN** its link SHALL deny all access immediately

#### Scenario: Change a tier
- **WHEN** the owner changes a share's tier
- **THEN** the new tier SHALL be enforced on the next request, without requiring guests to
  reload

### Requirement: Named Guest Contributions

Before a guest's first contribution, the web interface SHALL ask for a display name; each
contribution SHALL be stored with that name as attribution (see identity spec).

#### Scenario: Guest comments
- **WHEN** a guest of a `comment` or `comment+rate` share posts a first comment
- **THEN** the interface SHALL ask for a display name first
- **THEN** the comment SHALL be stored with that display name, UTC creation time, and a
  stable comment ID

### Requirement: Live Share Content

A share SHALL be a live view of its source folder, project, or collection (ADR-008):
photos added after share creation SHALL appear in the gallery once their web-sized
renditions have been generated, and photos removed SHALL no longer be served.
When the owner removes a photo from a collection, the Hub SHALL delete that
photo's rendition rows and stored rendition files (best-effort after commit;
failures are logged and do not restore serving). Share revocation or expiration
SHALL NOT delete rendition files — access is denied only, and the owner can
extend an expiration to restore access (ADR-011 point 2 unchanged).

#### Scenario: Photo added after sharing
- **WHEN** the owner adds a photo to the shared collection and syncs
- **THEN** the photo SHALL appear in the gallery after its rendition is generated

#### Scenario: Photo removed after sharing
- **WHEN** the owner removes a photo from the shared collection
- **THEN** the photo SHALL no longer be served through the share
- **AND** the Hub SHALL delete the photo's rendition rows and stored files

#### Scenario: Share ends
- **WHEN** a share is revoked or reaches its expiration
- **THEN** access through that share SHALL be denied
- **AND** the underlying rendition files SHALL be kept (other shares of the same
  collection and extend-to-restore are unaffected)

### Requirement: Guest Contribution Lifecycle

Guests SHALL be able to edit and delete their own contributions during their browser
session. The owner SHALL be able to moderate-delete any guest contribution. Deletions
SHALL be tombstones that propagate to all synced clients; edits SHALL increment the
contribution's revision while keeping its original author and creation time.

#### Scenario: Guest edits their own comment
- **WHEN** a guest edits their comment in the same browser session
- **THEN** the comment SHALL be updated with an incremented revision, keeping the original
  author and creation time

#### Scenario: Owner moderates a guest comment
- **WHEN** the owner deletes a guest comment
- **THEN** a tombstone SHALL be created and propagated to all synced clients

### Requirement: Guest Feedback Reaches the Owner

Guest comments, ratings, and color tags SHALL be stored as change records and SHALL sync
to the owner's Lumenark application. Guest comments SHALL merge into the owner's comment
thread using the same stable-ID, revision, and tombstone model as local comments,
attributed with the guest's display name and marked as received via the Hub. Guest
ratings and color tags SHALL be stored as per-author annotations (ADR-007) and SHALL NOT
overwrite the owner's own rating or color label unless the owner explicitly adopts them.

#### Scenario: Owner syncs after guest activity
- **WHEN** a guest has commented on a shared photo and the owner syncs
- **THEN** the comment SHALL appear in the owner's Lumenark comment thread with the
  guest's display name and a via-Hub marker

#### Scenario: Guest rates a photo
- **WHEN** a guest assigns a star rating under a `comment+rate` share
- **THEN** the rating SHALL be stored as the guest's annotation and the owner's own
  rating SHALL remain unchanged unless the owner explicitly adopts it
