# Web Gallery Spec Delta — Desktop Client Support

Delta for the `web-gallery` domain. On archive, ADDED requirements merge into
[`openspec/specs/web-gallery/spec.md`](../../../../specs/web-gallery/spec.md).
See the [change proposal](../../proposal.md), [design](../../design.md), and
[tasks](../../tasks.md).

## ADDED Requirements

### Requirement: Rendition Cache Busting

Gallery rendition URLs SHALL carry a content version parameter `?v=` with the first
16 hex digits of the rendition's SHA-256. Responses for the current version SHALL be
served with `Cache-Control: public, max-age=31536000, immutable`; responses for any
other or absent version SHALL be served with `Cache-Control: no-cache`, so old links
keep working and revalidate instead of showing a replaced picture indefinitely.

#### Scenario: Current version requested
- **WHEN** a visitor requests a rendition URL whose `v` matches the current content
- **THEN** the Hub SHALL serve it with the immutable year-long cache header

#### Scenario: Stale version requested
- **WHEN** a visitor requests a rendition URL with an outdated or missing `v` after
  the picture was replaced
- **THEN** the Hub SHALL serve the current picture with `Cache-Control: no-cache`

### Requirement: One Rendition Format per Photo

A photo SHALL have at most one gallery rendition format at a time. Uploading a
rendition in one format SHALL remove the other format's stored file and record for
that photo in the same transaction, so an old WebP cannot hide a newly uploaded JPEG
(or vice versa).

#### Scenario: Format replaced
- **WHEN** the owner uploads a JPEG rendition for a photo that has a WebP rendition
- **THEN** the WebP SHALL be removed and the gallery SHALL serve only the JPEG

### Requirement: Gallery Feedback Notifications

When a guest contributes to a share (comment, rating, or color tag), the Hub SHALL
send a `feedback` hint event on the notification stream (sync spec, Targeted Event
Notifications) to the share's owner only. The hint SHALL carry the share id and no
contribution content; the owner pulls the contribution through the existing APIs.

#### Scenario: Guest comments on a share
- **WHEN** a guest posts a comment on a share whose owner holds an open notification
  stream
- **THEN** the owner SHALL receive a `feedback` hint with the share id
- **AND** no other connected user SHALL receive it
