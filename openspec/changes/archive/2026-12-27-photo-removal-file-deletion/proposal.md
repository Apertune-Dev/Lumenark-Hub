# Photo Removal File Deletion — Proposal

## Why

Removing a photo from a collection (`DELETE /api/v1/photos/{id}`) currently
soft-deletes the photo row and stops serving it, but leaves its rendition rows
and stored files on the Hub's disk forever. The owner has decided (2026-12-27)
that the Hub should delete the files when a photo is taken out. Orphaned
renditions waste disk and keep removed pictures recoverable from the server's
filesystem.

Share links ending (revoke/expiration) is explicitly **out of scope**: the
owner decided to keep the current access-denied-only behavior there (ADR-011
point 2 and the sharing spec's extend-to-restore guarantee remain in force;
renditions belong to the collection, not to a share, so deleting on one
link's end would break other shares of the same collection).

## What Changes

- `DELETE /api/v1/photos/{id}` additionally deletes the photo's rendition
  rows (in the same transaction as the soft-delete) and best-effort deletes
  the stored rendition files after commit, using each row's `storage_key`.
- The sharing spec's "Live Share Content" requirement gains the file-deletion
  behavior (delta in `specs/sharing/spec.md`).
- Guest contributions on the removed photo are unchanged (moderation history
  is kept) — out of scope for this change.

## Scope

- **In:** photo removal via `DELETE /api/v1/photos/{id}` (the only photo
  removal path) deletes rendition rows + files.
- **Out:** share revocation/expiration (files kept, access denied only);
  guest contributions on removed photos; collaboration project files
  (ADR-013 model unchanged); relay copies (already TTL-cleaned).

## Open points

None — behavior and failure semantics are specified in the design.
