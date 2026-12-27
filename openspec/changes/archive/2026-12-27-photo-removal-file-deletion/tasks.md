# Photo Removal File Deletion — Tasks

Two PRs: (A) this OpenSpec change for owner approval; (B) implementation +
spec merge + archive, after A merges. One branch per PR, never commit to
`main`. All five checks pass on both; `docs/api.md` updated in B.

## PR A — OpenSpec change (this PR)

- [x] A.1 Proposal, design, tasks, and the sharing-spec delta (this change
      directory).
- [x] A.2 `python3 scripts/check_docs.py` and the script unittests pass.
- [x] A.3 Stop for owner approval before any implementation (ADR-002).

## PR B — Implementation (after A merges)

- [x] B.1 db: `list_rendition_storage_keys(conn, photo_id)` and
      `delete_renditions_for_photo(conn, photo_id)`.
- [x] B.2 `delete_photo`: transaction { soft-delete + delete rendition rows
      collecting storage keys }, then best-effort `store.delete` per key
      after commit (failures logged, not fatal); audit unchanged.
- [x] B.3 Tests: removal deletes rows + store files; other photos of the
      same collection keep theirs and stay served; removal without
      renditions still 204; removed photo no longer served (re-asserted).
- [x] B.4 Update `docs/api.md` (`DELETE /api/v1/photos/{id}` row).
- [x] B.5 Merge the delta into `openspec/specs/sharing/spec.md` and archive
      the change to `openspec/changes/archive/<date>-photo-removal-file-deletion/`.
- [x] B.6 All five checks pass.
