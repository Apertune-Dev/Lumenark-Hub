# Photo Removal File Deletion — Design

Small change; one handler, two new db functions, one spec delta.

## Current behavior (verified on main)

`delete_photo` (routes.rs) soft-deletes the photo row (`removed_at = now()`)
and audits `photo.remove`. Rendition rows (`renditions` table) and stored
files (keyed per collection+photo+format via `rendition_key`, each row
carrying its `storage_key`) are left behind. Galleries stop serving the
photo because list queries filter `removed_at`.

## Design

**Handler flow** (`delete_photo`):

1. Authorize as today (authed key + owned collection; 404 conventions
   unchanged).
2. One transaction: `remove_photo` (soft-delete) + delete the photo's
   rendition rows, collecting their `storage_key`s.
3. After commit: best-effort `store.delete(storage_key)` for each key.
   Failures are logged, not fatal — the photo is already removed and no
   longer served; an orphaned file is an ops cleanup issue, not a correctness
   issue. (Mirrors the relay-copy purge pattern in `upload_file_request_file`.)
4. Audit `photo.remove` as today.

Deleting the DB rows in the same transaction as the soft-delete guarantees a
gallery can never serve a removed photo's rendition row, even if a file
delete later fails. Deleting files only after commit avoids rows pointing at
missing files if the transaction rolls back.

**New db functions:**

- `list_rendition_storage_keys(conn, photo_id) -> Vec<String>` — the
  `storage_key`s of a photo's rendition rows.
- `delete_renditions_for_photo(conn, photo_id) -> u64` — delete the rows,
  returning the count.

**Failure semantics:** file deletion is best-effort post-commit (logged);
row deletion is transactional with the soft-delete. A removed photo is never
served regardless of file-delete outcome.

**Unchanged:** share revoke/expiration (access denied only, files kept —
owner decision 2026-12-27; ADR-011 point 2 remains in force); guest
contributions on removed photos; the photo row itself stays soft-deleted;
re-adding a photo means a new photo id and fresh rendition uploads.

## Testing

- Remove a photo with renditions: rows gone, store files gone
  (MemoryStore), audit entry present, response 204.
- Other photos of the same collection keep their renditions and remain
  served through the share.
- Removing a photo without renditions still works (204).
- Gallery detail/grid for the removed photo: not served (existing
  behavior, re-asserted).
