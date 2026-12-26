# ADR-008: Shares are live views of their source collection

- **Status:** Accepted
- **Deciders:** Project owner
- **Date:** 2026-12-26

## Context

A share is created for a folder, project, or collection. The specs must state whether the
share freezes its content at creation time (snapshot) or follows the source over time
(live view). This decision affects the rendition pipeline, sync, and what owners expect
when they add photos to an already-shared collection.

## Decision

A share SHALL be a **live view** of its source folder, project, or collection:

- Photos added to the source after share creation SHALL appear in the gallery once their
  web-sized renditions have been generated.
- Photos removed from the source SHALL no longer be served through the share
  (tombstoned).
- Permission tier, expiration, and revocation continue to apply to the whole live view.

## Consequences

- The rendition pipeline must react to collection membership changes, not only to share
  creation.
- Owners do not need to re-share when a collection grows; gallery content stays current
  automatically.
- Snapshot-style shares (frozen content) are not supported in the initial release; if
  needed later, they require a new ADR that replaces this one.
