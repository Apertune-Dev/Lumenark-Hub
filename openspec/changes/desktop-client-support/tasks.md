# Desktop Client Support — Tasks

Implementation order follows the owner's tasking: one branch and pull request per
slice, never commit to `main`, PRs base `main`, merge in order. Every slice must pass
all five checks (`cargo fmt --all -- --check`; `cargo clippy --workspace --all-targets
-- -D warnings`; `DATABASE_URL=postgres://hub:hub@localhost:55432/lumenark_hub cargo
test --workspace --all-targets`; `python3 scripts/check_docs.py`; `python3 -m unittest
discover -s scripts -p 'test_*.py'`) and update `docs/api.md`. Migrations are
append-only. No implementation before this change is approved.

## Slice 1 — Rate limits and push size (H2, H4)

- [ ] 1.1 Add `HUB_KEY_RATE_LIMIT_PER_MIN` (default 600) AppState field, builder, and
  env parsing; key-bucketed limiter beside the existing IP limiter (H2 design §H2).
- [ ] 1.2 Combined auth-and-rate-limit flow on the authed group: valid key → key
  bucket; missing/invalid key → IP bucket then 401; separate buckets; keep ignoring
  `X-Forwarded-For`; `/events` stays exempt.
- [ ] 1.3 `Retry-After` (seconds) on every 429 response.
- [ ] 1.4 `HUB_MAX_PUSH_BYTES` (default 32 MiB) AppState field, builder, env parsing;
  `DefaultBodyLimit` on `POST /projects/{id}/changes`; JSON `413 too_large` with the
  limit in the message (error-mapping layer per design §H4).
- [ ] 1.5 Update `docs/deployment.md`, `packaging/hub.env`, `docs/api.md`.
- [ ] 1.6 Tests: 100 quick requests with a valid key pass; failures from the same
  address stay limited and do not block that key; every 429 carries `Retry-After`; a
  20 MiB push passes; a push above the limit gets 413 `too_large` with the limit in
  the message; `/events` remains exempt.

## Slice 2 — Joining identities and owner-only audit (H1)

- [ ] 2.1 Migration: `users.is_hub_owner` (default false, set for the existing owner);
  `project_collaborators.ended_at`; `/enroll` sets `is_hub_owner` on the first user.
- [ ] 2.2 Public `POST /api/v1/projects/invitations/join` (`{"code","api_key","label",
  "display_name"}` → `{"key_id","project_id"}`), one transaction, rate-limited like
  `/pair`; keep `/projects/invitations/redeem` unchanged for existing keys.
- [ ] 2.3 Owner-only guards (403 `forbidden`): project, collection, and share
  creation, and `GET /audit` (same PR as join — security fix).
- [ ] 2.4 Membership checks by **user** everywhere: requests, events stream filter,
  removal (removes all of the user's rows in the project).
- [ ] 2.5 `DELETE /projects/{id}/membership` (member leaves; owner gets 400); removal
  and leave set `ended_at` instead of deleting rows; re-invite clears it.
- [ ] 2.6 Update `docs/api.md`.
- [ ] 2.7 Tests: join with used, expired, and wrong codes; two simultaneous requests
  with one code (exactly one succeeds); the new user cannot reach other projects,
  galleries, or `GET /audit`, and cannot pair with the owner; a member's second key
  has the same access and loses it when the member leaves or is removed; owner gets
  400 on leave.

## Slice 3 — Member roles (H3)

- [ ] 3.1 Migration: `role` on `project_collaborators` and `project_invite_codes`
  (`view` / `comment+rate` / `edit`, default `edit`, CHECK constraint).
- [ ] 3.2 Capability map enforced at push time (design §H3 table); disallowed change →
  per-change `{"status":"forbidden","id":…}`, batch continues; role read at push time.
- [ ] 3.3 `POST /projects/{id}/invite-codes` accepts `role`; new owner-only `PATCH
  /projects/{id}/collaborators/{key_id}` (whole user); caller's role returned with
  projects, each member's role with collaborators; file-request upload requires
  `edit`.
- [ ] 3.4 Update `docs/api.md`.
- [ ] 3.5 Tests: each record type with each role; a mixed batch (allowed + forbidden
  changes in one push); a role lowered between edit and push is refused; `view` and
  `comment+rate` cannot delete photos; invite codes carry their role into membership.

## Slice 4 — Files on members' computers (H8)

- [ ] 4.1 Migrations: `projects.propagate_file_deletion` (default false);
  `project_changes.delete_files` (default false).
- [ ] 4.2 `propagate_file_deletion` in project create/read/PATCH; owner-only to
  change; audit-logged.
- [ ] 4.3 Hub stamps accepted `photo` tombstones with `delete_files` = the setting's
  value at that moment; client-sent values ignored; returned in pull and snapshot;
  all other and existing changes `false`.
- [ ] 4.4 `membership_ended`: former members (removed/left) and members of deleted
  projects get 403 code `membership_ended`; strangers still 404; re-invite restores
  normal answers.
- [ ] 4.5 Deprecate `file_cache_ttl_seconds`: accept, ignore, always return `null`;
  document in `docs/api.md` and `docs/versioning.md`; relay-copy TTL
  (`HUB_FILE_REQUEST_TTL_SECONDS`) unchanged.
- [ ] 4.6 New ADR replacing ADR-011 points 1 and 3; update ADR-011 status and the
  decisions index; remove "Collaboration File Cache TTL" from
  `openspec/specs/collaboration/spec.md` is **not** done here — spec text merges at
  the finale (slice 6); the ADR lands in this slice.
- [ ] 4.7 Update `docs/api.md`.
- [ ] 4.8 Tests: `propagate_file_deletion` is `false` for new and existing projects
  and only the owner can change it; a deleted photo has `delete_files: false` with
  the setting off and `true` with it on; changing the setting does not alter earlier
  changes; a client-sent `delete_files` value is ignored; a removed member, one who
  left, and a member of a deleted project get `membership_ended`; a stranger gets
  404; a re-invited member has normal access.

## Slice 5 — Events, gallery cache busting, recovery (H5, H6, H7)

- [ ] 5.1 Generalized event hints with kind + audience (design §H5); new events
  `file_requested`, `file_ready`, `membership`, `feedback` with their audiences;
  publish points wired; `head`/`changes`/`ping` unchanged.
- [ ] 5.2 H6: rendition URLs carry `?v=<first 16 hex of sha256>`; current value →
  `immutable`, otherwise `no-cache` (old links work); uploading one format removes
  the other format of that photo in the same transaction.
- [ ] 5.3 H7: `/recover` also creates and returns a new `recovery_code` in the same
  transaction; new owner-only `POST /api/v1/recovery-code`; both audit-logged without
  logging the code.
- [ ] 5.4 Keep first-upload-wins 409 on file requests; add the required tests.
- [ ] 5.5 Update `docs/api.md`.
- [ ] 5.6 Tests: each event reaches only its intended receivers (including
  requester-exclusion and owner-only audiences); the rendition address changes with
  its content and both cache headers are correct; uploading a JPEG removes the WebP
  and vice versa; recovering twice in a row works; `POST /recovery-code` is
  owner-only and rotates the code.

## Slice 6 — Finale: merge specs, archive, roadmap

- [ ] 6.1 Merge the five delta specs into `openspec/specs/{identity,collaboration,
  platform,sync,web-gallery}/spec.md` (ADDED appended, MODIFIED replaced, REMOVED
  deleted) and archive the change to `openspec/changes/archive/<date>-desktop-client-support/`.
- [ ] 6.2 Add the milestone row to `docs/roadmap.md` (numbering per open point ③ in
  the proposal — confirm against the release-automation milestone at merge time).
- [ ] 6.3 Decide and apply the version bump (open point ① — 0.2.0 recommended):
  `Cargo.toml` workspace version, `docs/api.md` version note, changelog/release notes.
- [ ] 6.4 Reconcile `docs/versioning.md` with whatever release-automation PRs merged
  meanwhile (open point ④).
- [ ] 6.5 Final report to the owner: new routes, fields, status values, events, and
  environment variables, and which Hub version contains them — so the Lumenark
  desktop client can be built against them.
- [ ] 6.6 All five checks pass on the finale PR.
