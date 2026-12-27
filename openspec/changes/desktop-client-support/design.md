# Desktop Client Support — Design

Technical design for H1–H8. All findings verified against `main` @ `4d38b7a`; section
numbers match the proposal. Migrations are append-only (new files, never edits).

## H1 — Invited people get their own identity (identity + collaboration)

**Join route.** `POST /api/v1/projects/invitations/join` in the **public** router
group (rate-limited like `/pair` — after H2 the public group keeps the per-IP limit
for unauthenticated traffic). Body `{"code","api_key","label","display_name"}` →
`{"key_id","project_id"}`. One transaction: validate the code with the same rules as
`redeem_project_invite_code` (exists, not expired, not used, attempt limit) → create a
new user + device key (reuse the identity crate's key-creation path) → add the
membership with the invite code's role (H3) → mark the code used → audit
(`project.member_join`). Two simultaneous requests with one code: the code row is
locked/conditionally updated so exactly one succeeds (verify the existing redeem
locking pattern and reuse it).

**`users.is_hub_owner`.** Migration: `ALTER TABLE users ADD COLUMN is_hub_owner
BOOLEAN NOT NULL DEFAULT false;` then set it for the existing owner (the earliest
`created_at` user — there is exactly one today). `/enroll` sets it on the first user
(the `count_users == 0` path). Owner-only guards (403 `forbidden` for non-owners):
`POST /projects`, `POST /collections`, `POST /shares`, `GET /audit` — the audit
restriction lands in the **same PR** as join (task requirement; fixes the current
whole-Hub log exposure). Non-owners keep `/pairing-codes` + `/pair`, which already
attach new keys only to the code creator's user (verified) — no change needed, tests
still required.

**Membership by user everywhere.** `is_project_member` currently matches
`project_collaborators.key_id`; `list_projects_for_user` matches any key of the user —
the mismatch that 404s a second computer. Change: membership checks compare
`project_collaborators.user_id` to the key's user (ownership unchanged); add
`list_project_ids_for_user` and switch the events stream membership filter
(`list_project_ids_for_key` → per-user) and removal (`DELETE
/projects/{id}/collaborators/{key_id}` removes **all rows of that user** in the
project; H3's role PATCH likewise applies to the whole user). `member_project` and
every project-scoped handler inherit the per-user rule through `is_project_member`.

**Leaving and ended memberships.** Add `ended_at TIMESTAMPTZ` to
`project_collaborators` (migration). Removal and leave **set `ended_at`** instead of
deleting the row — the record H8 needs. Membership checks exclude ended rows.
`DELETE /projects/{id}/membership` lets a member leave (sets `ended_at` for their
user's rows); the owner gets `400` (owner access comes from ownership, not
membership). Re-invite (join/redeem) clears `ended_at` (or inserts a fresh row for a
new key) so normal answers return (H8).

## H2 — Rate limits (platform)

Replace the single IP limiter on the authed group with a combined
auth-and-rate-limit flow (design decision: the current order — rate limit before
auth — cannot see the key, and auth-first would let failed authentications bypass
limiting entirely):

- Valid bearer key → bucket `key:{key_id}` on a new limiter
  (`HUB_KEY_RATE_LIMIT_PER_MIN`, default **600**).
- Missing/invalid key (including failed authentication) → bucket `ip:{addr}` on the
  existing limiter (default **10**), then the normal 401.
- Separate buckets ⇒ failures from an address never block valid keys from it.
- `X-Forwarded-For` stays ignored (peer IP from `ConnectInfo` only).
- Every 429 carries `Retry-After` in seconds, computed from the limiter's
  earliest-allowed instant (governor's `NotUntil` error; fall back to the window
  length if unavailable — resolve the exact governor 0.10 API at apply).
- Public group (enroll/pair/recover/join/health/version) keeps the per-IP limiter
  only. `/events` stays exempt (stream cap bounds it).
- New AppState field + builder + `HUB_KEY_RATE_LIMIT_PER_MIN` env; update
  `docs/deployment.md` and `packaging/hub.env`.

## H3 — Roles of project members (collaboration + sync)

**Migration:** `ALTER TABLE project_collaborators ADD COLUMN role TEXT NOT NULL
DEFAULT 'edit'` and same for `project_invite_codes`, with `CHECK (role IN ('view',
'comment+rate', 'edit'))`. Existing rows get `edit` via the default.

**Role → capability map** (owner always has all rights, bypassing role checks):

| Capability | view | comment+rate | edit |
|---|---|---|---|
| pull, snapshot, events, request + download files | yes | yes | yes |
| push `comment`, `rating`, `color_tag` | no | yes | yes |
| push `photo` (incl. delete), `keyword`, `metadata_field`, `edit_graph`, `project` | no | no | yes |
| upload requested files (relay) | no | no | yes |

**Enforcement at push time** (sync): the push handler loads the caller's role per
change batch and maps `record_type` (validated set: `photo`, `comment`, `rating`,
`color_tag`, `keyword`, `metadata_field`, `edit_graph`, `project`) to the minimum
role. A change the role does not allow gets the per-change result
`{"status":"forbidden","id":…}` (new `PushResult::Forbidden` variant); the rest of
the batch is still processed. Because the role is read at push time, offline changes
made before a downgrade are refused.

**API:** `POST /projects/{id}/invite-codes` accepts `role` (absent → `edit`,
preserving current behavior). New `PATCH /projects/{id}/collaborators/{key_id}`
`{"role":…}` — owner only, applies to the whole user's rows. Project responses gain
the caller's `role`; collaborator listings gain each member's `role`. Role changes
publish the H5 `membership` event.

## H4 — Size of pushes (sync)

`POST /projects/{id}/changes` gets `DefaultBodyLimit::max(state.max_push_bytes)` on
the POST method router (pull is unaffected). New AppState field + builder +
`HUB_MAX_PUSH_BYTES` env, default **32 MiB** (33554432). To return the JSON error
shape rather than axum's plain-text rejection, map the body-limit rejection through
`HandleErrorLayer` (or equivalent) to `ApiError` 413 `too_large` with the limit in
the message ("push exceeds the N byte limit"); keep a handler length check as
defense in depth. Resolve the exact axum 0.8 error-mapping API at apply; the
rendition route's M6 pattern is the reference.

## H5 — More events on `GET /events` (sync + web-gallery)

Generalize the hint envelope: `ChangeHint {project_id, seq}` becomes an event hint
with a **kind** and an **audience** descriptor; stream tasks match the audience
against their key/user/memberships before forwarding (membership data already
loaded per H1). New kinds (all hints without content; pulling stays authoritative):

| Event | Data | Audience |
|---|---|---|
| `file_requested` | `{"project_id","request_id"}` | project members with `edit`, **except the requester** |
| `file_ready` | `{"project_id","request_id"}` | only the requester (their user, per H1) |
| `membership` | `{"project_id"}` | the member who was added, removed, left, or changed role (their user) |
| `feedback` | `{"share_id"}` | only the owner of the share (user) |

Publish points: file-request creation (`file_requested`), relay upload completion
(`file_ready`), membership add/remove/leave/role-change (`membership`), guest
contribution create/update in the gallery (`feedback`). The SSE event names map
one-to-one (`event: file_requested` etc.); `head`/`changes`/`ping` are unchanged.
First-upload-wins on file requests **already exists** (verified: non-`pending`
requests get 409) — keep, add the required tests.

## H6 — Replaced gallery pictures (web-gallery)

- Rendition URLs become `/s/{token}/renditions/{id}.{format}?v=<first 16 hex of the
  rendition's sha256>`; the gallery queries already join rendition rows — extend them
  to select `sha256` for the templates (both `img src` sites).
- `serve_rendition` compares the `v` query value with the current sha256 prefix:
  match → `Cache-Control: public, max-age=31536000, immutable` (ETag unchanged);
  mismatch or absent → `Cache-Control: no-cache` so old links still work and
  revalidate.
- `upload_rendition` deletes the **other** format's row and stored file for that
  photo in the same transaction as the upsert (new `db::delete_rendition` +
  `store.delete`), so an old WebP can no longer hide a newly uploaded JPEG.

## H7 — Recovery code (identity)

- `identity::recover` currently marks the code used, revokes all keys, and returns
  only the key id (verified). Change: in the **same transaction**, generate and store
  a new recovery code (hash-only, same generation path as enrollment) and return it:
  response becomes `{"key_id","recovery_code"}` (additive field). Recovering twice in
  a row then works.
- New `POST /api/v1/recovery-code` (Hub owner only): invalidates the active code(s)
  and creates a replacement, returned once. Check the `recovery_codes` table shape at
  apply (active-code lookup exists) and invalidate all prior rows for the user.
- Audit both flows (`recovery.used`, `recovery.rotated`) **without logging the code**.

## H8 — Files on the computers of members (collaboration + sync + ADR)

**No expiration.** Remove the collaboration spec requirement "Collaboration File
Cache TTL" (delta REMOVED). Deprecate `file_cache_ttl_seconds`: still accepted in
create/PATCH requests, ignored, and **always returned `null`** in project responses
(column stays in the DB — append-only migrations; no released client uses it).
Document in `docs/api.md` and `docs/versioning.md`. Hub relay copies are unaffected:
`HUB_FILE_REQUEST_TTL_SECONDS` housekeeping unchanged.

**`propagate_file_deletion`.** Migration: `ALTER TABLE projects ADD COLUMN
propagate_file_deletion BOOLEAN NOT NULL DEFAULT false`. Accepted in create/PATCH,
returned in reads; **owner-only** to change; changes audit-logged
(`project.settings` with details). Off (default): photo deletion notices behave as
today — no file deleted on any other computer. On: other clients also delete the
file they received.

**`delete_files` stamp.** Migration: `ALTER TABLE project_changes ADD COLUMN
delete_files BOOLEAN NOT NULL DEFAULT false`. When the Hub **accepts** a `photo`
tombstone, it stamps `delete_files` with the project's `propagate_file_deletion`
value **at that moment**; any client-sent value is ignored (not deserialized).
Returned in pull and snapshot. All other record types and all existing rows keep
`false`. Consequences (spec-stated): turning the setting on later never deletes files
for earlier changes; turning it off never revokes accepted ones; deleting only the
local file without removing the photo from the project is never sent; `delete_files`
applies only to files received from others — a member who added a photo keeps their
own original (client enforces; stated in the collaboration delta).

**`membership_ended`.** Project-scoped requests from a former member (removed or
left — `ended_at` set) or a member of a deleted project get **403** with code
`membership_ended` instead of 404. People who were never members still get 404 (no
existence leak). Re-invite restores normal answers. **Only this answer** tells a
client that access has ended and may then delete received files; `401`, `404`,
timeouts, or missing events must never be taken as a reason to delete files (stated
in the sync delta). The Hub never requires deletion; the client offers it to the
user.

**Decision record.** New ADR (013) replacing ADR-011 points 1 and 3 (no deletion on
other machines; cache TTL) with the owner's new decisions; ADR-011 status updated to
note the partial replacement (points 2, 4, 5 stay); decisions index updated. ADR
number confirmed against the index at apply (012 is the latest).

## Testing strategy

Per-slice tests mapped from the task's required list live in `tasks.md`. In-process
HTTP tests drive streams directly (M7 pattern); timing-sensitive assertions skip
heartbeat pings (M7 fix pattern). Live smoke per slice where behavior is
operator-visible (rate limits via curl bursts, SSE events via `curl -N`, cache
headers via `curl -I`).
