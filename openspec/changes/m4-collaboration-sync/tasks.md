# M4: Collaboration & Sync — Tasks

Apply phase plan. Five slices, each an independently green PR (all five checks), all
PRs base `main` with locally cumulative branches, merged in order (M1–M3.5 convention).
Slice 1 is purely additive schema + db; slices 2–4 build endpoints on it; slice 5 is
verification, docs, and archive. Expected atomicity constraint (M3.5 lesson): behavior
switches and their tests must land in the same slice — do not split a behavior change
from its test migration.

## Slice 1 — Schema & db layer

- [x] Migration `20261227000106_m4_collaboration.sql` exactly per design §1 (append-only;
  `ALTER TABLE users ADD COLUMN display_name`; projects, project_collaborators,
  project_invite_codes, project_changes, file_requests + indexes)
- [x] db crate: row types + query functions (projects CRUD + settings, collaborator
  add/list/remove + membership check, invite code create/redeem (hashed, single-use,
  attempt-limited), change insert with dedup + pull-since-cursor + conflict-lookup
  queries, file-request status transitions), all taking `&mut PgConnection`
- [x] db tests: constraints, dedup on change ID, cursor pagination, conflict-lookup
  semantics, invite single-use/expiry, membership revocation
- [x] `cargo clean -p lumenark-hub-db` after adding the migration (sqlx compile-time
  dir reading); all five checks green

## Slice 2 — Projects & invitations endpoints

- [x] Routes per design §2: create/list/get/patch/delete project, invite-code create,
  redeem, collaborator list/remove, `PATCH /api/v1/identity/display-name`
- [x] Membership + owner authorization helpers (404 for non-members, no existence
  leak); owner-only checks; removed-key pushes rejected
- [x] Project deletion writes tombstone change records + revokes memberships
- [x] Settings changes (`original_sync_enabled`, `file_cache_ttl_seconds`) audit-logged
- [x] api tests: invite/redeem journey, removal effect, non-member 404s, settings
  round-trip, display-name set + attribution snapshot basis
- [x] All five checks green

## Slice 3 — Change log & sync endpoints

- [x] `POST /api/v1/projects/{id}/changes` (push): batch, per-change results
  (accepted/duplicate/conflict/invalid), `base_cursor` conflict detection per design §3,
  attribution (key id + display-name snapshot), idempotent dedup
- [x] `GET /api/v1/projects/{id}/changes` (pull): `since` cursor, limit, delivery order
  by seq, `pending_file_requests` in response (empty until slice 4)
- [x] `GET /api/v1/projects/{id}/snapshot` (baseline): full log + cursor
- [x] api tests: push/pull round-trip between two keys, retry-dedup, conflict on same
  field vs merge on different fields, interrupted-resume cursor semantics, baseline
  snapshot completeness, removed-collaborator push rejected
- [x] All five checks green

## Slice 4 — File requests (store-and-forward)

- [x] Relay storage: filesystem via existing storage trait under `relay/` prefix;
  config `HUB_RELAY_DIR`, `HUB_MAX_FILE_RELAY_BYTES` (default 512 MiB),
  `HUB_FILE_REQUEST_TTL_SECONDS` (default 7 days) — wire into `AppState`/config like
  existing storage settings
- [x] Routes per design §4: create request, status, holder upload (PUT), requester
  download (GET, delete-after-delivery), cancel; collaborators-only authorization;
  requester-only download
- [x] Pull response surfaces pending requests to syncing members (slice 3 field
  populated)
- [x] Housekeeping task: cancel stale pending requests + purge relay copies (startup +
  periodic, nonce-cleanup pattern)
- [x] api tests: request queued while no holder online → holder syncs, sees pending
  request, uploads → requester downloads → relay copy deleted; non-member 404;
  requester-only download enforced; size cap 413; cancel purges relay copy
- [x] All five checks green

## Slice 5 — Journey, docs & archive

- [ ] End-to-end journey test (api tests): two-key collaboration — project creation,
  invite, bidirectional sync, conflict detection, removal, file request lifecycle
- [ ] Smoke script extended with a bearer-curl two-key collaboration flow; run against
  the real binary (like M3.5) and record the result in the PR
- [ ] `docs/api.md`: collaboration & sync section (all endpoints, request/response
  shapes, cursor semantics, conflict contract, file-request flow, settings)
- [ ] `docs/requirements.md` / `docs/roadmap.md`: M4 row → Done (on merge)
- [ ] Archive the change: `git mv openspec/changes/m4-collaboration-sync
  openspec/changes/archive/<date>-m4-collaboration-sync/`
- [ ] All five checks green

## Deferred (explicitly not M4)

- Conflict resolution endpoints + user dialog (M5)
- Hub-side log compaction / server-side state folding
- Bulk original-file transfer mechanics (Lumenark repo; Hub stores the setting only)
- TLS, packaging, backup/restore (M6)
- `auth_nonces` table drop (M6 cleanup candidate, from M3.5)
