# ADR-007: Guest contributions are per-author annotations synced to the owner

- **Status:** Accepted
- **Deciders:** Project owner
- **Date:** 2026-12-26

## Context

Guests contribute to shares through the web gallery (comments, and under `comment+rate`
shares also star ratings and color tags). Lumenark's catalog stores exactly one rating
and one color label per photo — the user's own — and one comment thread per photo
variant. Without an explicit model, a guest's rating could silently overwrite the owner's
rating, and guest feedback would never reach the owner's catalog at all.

## Decision

- Guest comments SHALL sync to the owner's Lumenark application and merge into the
  owner's comment thread using the same stable-ID, revision, and tombstone model as local
  comments (aligned with Lumenark's comment merge rules), attributed with the guest's
  display name and marked as received via the Hub.
- Guest ratings and color tags SHALL be stored as **per-author annotations**. They SHALL
  sync to the owner but SHALL NOT overwrite the owner's own rating or color label unless
  the owner explicitly adopts them.
- Guests can edit and delete their own contributions during their browser session; the
  owner can moderate-delete any guest contribution. Deletions are tombstones that
  propagate to all synced clients.

## Consequences

- The Hub data model must support per-author ratings and color labels, not one value per
  photo.
- The owner's Lumenark UI needs an explicit "adopt" action for guest ratings and labels;
  this is a coordinated Lumenark-side change.
- Comment merging reuses Lumenark's deterministic merge, so no new merge algorithm is
  needed for comments.
