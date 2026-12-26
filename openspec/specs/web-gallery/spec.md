# Web Gallery Spec

## Purpose

The browser-based web interface through which guests view shared photos as web-sized
images, and contribute comments, ratings, and color tags according to the share's
permission tier.

## Requirements

### Requirement: Web-Sized Images Only

The gallery SHALL serve web-sized renditions of photos (default maximum 2048 px on the
long edge, JPEG or WebP). Original photo files, including RAW files, SHALL NOT be served
through the gallery.

#### Scenario: Open a photo in the gallery
- **WHEN** a guest opens a photo in the detail view
- **THEN** the Hub SHALL serve a web-sized rendition of that photo
- **THEN** the original file SHALL NOT be downloadable through the gallery

#### Scenario: Rendition caching
- **WHEN** a rendition has already been generated for a photo
- **THEN** repeated views SHALL serve the cached rendition without regenerating it

### Requirement: Gallery Views

The gallery SHALL provide a grid view listing all photos of a share and a single-photo
detail view with available metadata (e.g. title, caption, capture time) and the photo's
comment thread, oldest first, showing author display name and UTC creation time.

#### Scenario: Browse a share
- **WHEN** a guest opens a valid share link
- **THEN** the grid view SHALL list the share's photos as web-sized images
- **THEN** selecting a photo SHALL open the detail view with metadata and comments

#### Scenario: Large gallery
- **WHEN** a share contains many photos (at least 1,000)
- **THEN** the gallery SHALL load progressively (lazy loading or pagination) so the page
  remains usable

### Requirement: Share-Link Access Control

Gallery access SHALL require a valid, unexpired share link. Expired or revoked shares
SHALL deny all access.

#### Scenario: Valid link
- **WHEN** a guest opens a share link that is valid and not expired
- **THEN** the gallery SHALL be displayed

#### Scenario: Expired link
- **WHEN** a guest opens a share link whose expiration date has passed
- **THEN** access SHALL be denied and the gallery SHALL NOT be displayed

#### Scenario: Revoked link
- **WHEN** the owner has revoked a share
- **THEN** its link SHALL deny all access immediately

### Requirement: Server-Side Permission Enforcement

The share's permission tier SHALL be enforced server-side on every interaction, not only
in the browser UI.

#### Scenario: Guest attempts a forbidden action
- **WHEN** a guest of a `read` share attempts to post a comment, rating, or color tag
  (through the UI or by calling the API directly)
- **THEN** the Hub SHALL reject the action

#### Scenario: Tier permits the action
- **WHEN** a guest of a `comment` share posts a comment
- **THEN** the Hub SHALL accept and store it with the guest's display name
- **WHEN** the same guest attempts to rate or color-tag
- **THEN** the Hub SHALL reject it (ratings and color tags require `comment+rate`)

### Requirement: Metadata Visibility

For each share, the owner SHALL choose which metadata fields are visible to guests.
Location and GPS data SHALL be stripped by default and SHALL only be visible when the
owner explicitly enables them.

#### Scenario: Default share settings
- **WHEN** an owner creates a share without changing metadata settings
- **THEN** guests SHALL see only non-sensitive metadata (for example title, caption,
  capture time) and SHALL NOT see GPS or location data

### Requirement: Accessibility

The gallery SHALL be operable with keyboard navigation alone, SHALL provide text
alternatives for photos, and SHALL meet common contrast guidelines.

#### Scenario: Keyboard-only visitor
- **WHEN** a guest navigates the gallery without a mouse
- **THEN** all views and contribution actions SHALL be reachable and operable
