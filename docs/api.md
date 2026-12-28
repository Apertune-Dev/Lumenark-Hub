# Lumenark Hub API (M1)

Base URL: `http://127.0.0.1:8080/api/v1` (default bind; override with
`HUB_BIND_ADDR`). Bodies are JSON. Errors follow
`{"error": {"code": "...", "message": "..."}}` with a stable machine-readable
`code`. Internal errors are logged server-side with their cause.

## Authentication (bearer API key, ADR-012)

Authenticated endpoints require one header:

| Header | Meaning |
|---|---|
| `Authorization` | `Bearer <api_key>` — the client-generated API key (64 hex chars = 32 random bytes) |

The Lumenark client generates the API key on first run (32 random bytes,
rendered as 64 lowercase hex characters) and stores it in the device's local
secure storage. The Hub stores only the **SHA-256 hash** of the key (the same
pattern as share tokens); plaintext keys are never logged or persisted. The
`Bearer` scheme is matched case-insensitively (RFC 7235). Missing, malformed,
unknown, or revoked keys are rejected with `401`.

**TLS:** a bearer key is replayable by anyone who intercepts it, so
non-localhost connections must be TLS-secured. Since M6 (OQ-14) the Hub
enforces this: plain-HTTP requests from non-loopback peers are refused with
`426 tls_required`; terminate TLS at a same-host reverse proxy (its upstream
connections arrive from loopback and pass). `HUB_REQUIRE_TLS=0` disables the
check for exotic topologies — with the security caveat that traffic then
crosses the network unencrypted. Localhost development may use plain HTTP.

## Endpoints

| Method & path | Auth | Purpose |
|---|---|---|
| `POST /enroll` | none (first run only) | Create the owner; returns a one-time recovery code + lockout warning |
| `POST /pairing-codes` | bearer | Create a single-use pairing code (10 min expiry, max 5 attempts) |
| `POST /pair` | none (redeems code) | Register an additional device key for the same user |
| `GET /keys` | bearer | List the user's device keys |
| `DELETE /keys/{id}` | bearer | Revoke a key, effective immediately |
| `POST /recover` | none (redeems recovery code) | Revoke all keys, register a new owner key; the response also carries a **new** recovery code (the redeemed one is used up), shown once with a lockout warning (desktop-client-support H7) |
| `POST /recovery-code` | bearer, **Hub owner only** | Replace the active recovery code; returns the new code once, with the lockout warning. The old code stops working immediately. Audit: `recovery.rotated` (the code itself is never logged) (desktop-client-support H7) |
| `POST /projects/invitations/join` | none (redeems invite code) | Join a project as a **new identity**: `{"code","api_key","label","display_name"}` → `{"key_id","project_id"}`; creates the user, key, and membership in one transaction (desktop-client-support H1). Invalid/expired/used/limit codes → `403 invalid_code`; an already-registered key → `400` |
| `GET /audit` | bearer, **Hub owner only** | List the 100 most recent audit entries; non-owner keys get `403 forbidden` |
| `GET /health` | none | Liveness probe (`ok`) |
| `GET /version` | none | Version report: `{"api_version": "1", "hub_version": "..."}` — see [versioning.md](versioning.md) |
| `GET /events` | bearer | Change-notification stream (SSE): server-sent hints that a project's change log grew — see [Change notifications](#change-notifications-sse-hint-channel) |

Request bodies: `enroll`/`pair`/`recover` take `{"api_key": "<64 hex
chars>", "label": "..."}` (the client-generated key); `pair`/`recover` also
take `"code"`. Pairing codes are 20 Crockford-base32 characters, recovery
codes 26; only their SHA-256 hashes are stored, like API keys.

Rate limit: requests with a valid bearer key are limited **per key**
(`HUB_KEY_RATE_LIMIT_PER_MIN`, default 600/minute); requests without a valid
key — missing, malformed, invalid, or revoked — are limited **per client IP**
(`HUB_RATE_LIMIT_PER_MIN`, default 10/minute) and then receive the normal
`401`. The two buckets are separate, so failures from one address never block
valid keys from that address, and `X-Forwarded-For` is ignored (TCP peer
address only). Every `429 rate_limited` response carries a `Retry-After`
header in seconds. `GET /api/v1/events` is exempt from the request limiter
(bounded by the per-key stream cap instead).

## Trying it locally (dev)

```bash
# Dev database and server (see AGENTS.md for details):
podman run -d --name lumenark-hub-pg -e POSTGRES_USER=hub -e POSTGRES_PASSWORD=hub \
  -e POSTGRES_DB=lumenark_hub -p 55432:5432 docker.io/library/postgres:18-alpine
HUB_DATABASE_URL=postgres://hub:hub@localhost:55432/lumenark_hub \
  cargo run -p lumenark-hub-app

# Generate a dev API key (never for production) — prints api_key=<64 hex>:
cargo run -p lumenark-hub-cli -- keygen

# Enroll (public, first run only) — save the recovery_code from the response!
curl -s -X POST http://127.0.0.1:8080/api/v1/enroll \
  -H 'content-type: application/json' \
  -d '{"api_key":"<api_key>","label":"my-laptop"}'

# Call an authenticated endpoint with the bearer header:
curl -s http://127.0.0.1:8080/api/v1/keys \
  -H "Authorization: Bearer <api_key>"
```

## M2 owner endpoints (collections, photos, renditions, shares)

All authenticated with the bearer API key like the M1 endpoints above
(`Authorization: Bearer <api_key>`). Creating collections and shares is
**Hub-owner only** (desktop-client-support H1): non-owner keys get
`403 forbidden`.

| Method & path | Purpose |
|---|---|
| `POST /api/v1/collections` | Create a collection `{"name": "..."}` → 201 (Hub owner only) |
| `POST /api/v1/collections/{id}/photos` | Add photo metadata `{"title","caption","capture_time","metadata"}` → 201 |
| `PUT /api/v1/photos/{id}/rendition?format=webp&width=2048&height=1365` | Upload rendition bytes (raw body) → rendition JSON |
| `POST /api/v1/shares` | Create a share `{"collection_id","tier","expires_at","allow_location","metadata_visibility"}` → 201 with `url` (token shown once; Hub owner only) |
| `GET /api/v1/shares` | List own shares with visible `contribution_counts` (never includes tokens or token hashes) |
| `PATCH /api/v1/shares/{id}` | Change tier and/or extend expiration `{"tier","expires_at"}` (M3; future-only, unset fields keep values) → updated share |
| `DELETE /api/v1/shares/{id}` | Revoke a share (idempotent) → 204 |
| `GET /api/v1/shares/{id}/contributions` | Moderation list: all comments (incl. tombstoned), ratings, and color tags (incl. hidden) of the share with author, timestamps, revisions, and flags (M3) |
| `PATCH /api/v1/contributions/{kind}/{id}` | Hide/unhide one contribution `{"hidden": bool}`, `kind` ∈ `comments\|ratings\|color_tags` (M3; comments map to the tombstone column) → `{"id","kind","hidden"}` |
| `DELETE /api/v1/photos/{id}` | Soft-remove a photo (M3; idempotent) → 204; the gallery then 404s it everywhere. The photo's rendition rows are deleted in the same transaction and its stored rendition files best-effort after commit (photo-removal-file-deletion change; file-delete failures are logged, not fatal) |

Rendition uploads carry raw image bytes as the request body — send them with
`curl --data-binary @file` (binary-safe) plus the bearer header. `format` must be
`jpeg` or `webp` and must match the sniffed magic bytes; the size limit is
`HUB_MAX_RENDITION_BYTES` (default 10 MiB, exceeded → `413 too_large`).
`width`/`height` are client-declared (the Lumenark app renders renditions;
the Hub does not transcode — ADR-010). Missing and foreign resources both
return `404 not_found` (no existence leak).

**One format per photo (desktop-client-support H6).** Uploading a rendition
removes the *other* format of that photo (row deleted in the same transaction;
the replaced file is deleted best effort after commit), so an old WebP can
never hide a newly uploaded JPEG in the gallery — and vice versa.

Share tokens are 256-bit random, Crockford-encoded (52 characters); only
their SHA-256 hash is stored, and the link `/s/<token>` is shown once in the
create response. `tier` is `read`, `comment`, or `comment+rate`;
`expires_at` is an RFC 3339 UTC timestamp and must be in the future
(expiration is mandatory — OQ-5 decided 2026-12-27; owners extend it via
`PATCH`). Tier and expiration changes take effect on the next request.
Owner actions
(`collection.create`, `photo.create`, `rendition.upload`, `share.create`,
`share.update`, `share.revoke`) are written to the audit log.

**Moderation and photo removal (M3).** The moderation list and hide/unhide
endpoints verify ownership via the contribution's share and collection before
any mutation; foreign and missing resources are indistinguishable (`404`, no
existence leak). Hide/unhide is audit-logged (`comment.hide` /
`comment.unhide`, `rating.hide`/…, `color_tag.hide`/… with the contribution
id as target). Hidden and tombstoned contributions stay listed in the
moderation list but are excluded from gallery rendering and
`contribution_counts`; the owner can unhide them at any time. Soft-removing a
photo sets `removed_at`: the grid, detail, rendition serving, and all
contribution endpoints then answer `404` for it. The photo's rendition rows
are deleted in the same transaction as the soft-delete and its stored
rendition files are deleted best-effort after commit (failures logged, not
fatal — photo-removal-file-deletion change); its contributions remain visible
in the moderation list. `photo.remove` is audit-logged once
per photo (repeat deletes are idempotent `204`s).

## Public gallery (`/s/{token}`)

No signatures — the link token is the only credential. All gallery routes
run behind share resolution: unknown or revoked tokens get `404 not_found`
(no existence leak), expired shares get `410 share_expired`.

| Method & path | Purpose |
|---|---|
| `GET /s/{token}` | Grid view (HTML): photos with renditions, paginated (`?page=`, `HUB_GALLERY_PAGE_SIZE` default 100), lazy-loaded images |
| `GET /s/{token}/photos/{photo_id}` | Detail view (HTML): rendition, visible metadata, comment thread oldest first |
| `GET /s/{token}/renditions/{photo_id}.{format}` | Rendition bytes (`image/jpeg` / `image/webp`) with `ETag` (SHA-256); `If-None-Match` returns `304`. Cache policy versioned by content — see below |

**Rendition cache versioning (desktop-client-support H6).** Gallery pages
link renditions as `/s/{token}/renditions/{photo_id}.{format}?v=<first 16
hex digits of the sha256>`. Only requests whose `v` matches the *current*
content hash get `Cache-Control: public, max-age=31536000, immutable`;
any other request — a stale `v`, or none at all — gets `Cache-Control:
no-cache` and still returns `200` with the current bytes. Old links
therefore keep working after a picture is replaced and pick up the new
image on their next load instead of showing a year-old cached copy.

Photos outside the share's collection return `404` through any gallery
route. Metadata rendering applies the share's `metadata_visibility.fields`
allow-list; GPS/location keys are stripped unless the share has
`allow_location: true` (web-gallery spec, metadata visibility). Pages are
server-rendered HTML (maud templates, ADR-009) with escaped interpolation,
alt text on every image, keyboard-operable native links, and WCAG AA
contrast.

## Guest contributions (`/s/{token}/photos/{photo_id}/...`)

No signatures — the link token plus the share's permission tier are the
credentials. Tier enforcement is **server-side on every request** (the UI
only renders the forms a tier allows): `read` shares get `403 forbidden` on
all contribution routes, `comment` shares allow comments only, and
`comment+rate` shares allow comments, ratings, and color tags.

| Method & path | Tier required | Body |
|---|---|---|
| `POST /s/{token}/photos/{photo_id}/comments` | `comment` or `comment+rate` | `{"author_name", "body"}` → 201 `{"id"}` |
| `POST /s/{token}/photos/{photo_id}/ratings` | `comment+rate` | `{"author_name", "value"}` (1-5) → `{"value", "revision"}` |
| `POST /s/{token}/photos/{photo_id}/color-tags` | `comment+rate` | `{"author_name", "color"}` (fixed palette: red, orange, yellow, green, blue, purple) → `{"color", "revision"}` |

Bodies may be JSON (API clients) or form-encoded (the server-rendered
browser forms on the detail page — no JavaScript required). Validation:
`author_name` 1-80 chars (the display-name prompt), comment `body` 1-2000
chars, rating `value` 1-5, color from the fixed palette. Ratings and color
tags upsert per (share, photo, author_name) with an incrementing revision —
guest values are per-author annotations and never overwrite the owner's own
(ADR-007). Contributions are rate-limited per IP + token (default 30/min,
`429 rate_limited` when exceeded) and audit-logged (`comment.add`,
`rating.set`, `color_tag.set`, guest actor = null). Unknown photos or
photos outside the share's collection return `404`.

## Guest sessions & contribution lifecycle (M3)

The first contribution under a display name claims it for that share and
issues a **guest session cookie**: `Set-Cookie: lumenark_guest=<hex>;
HttpOnly; SameSite=Lax; Path=/s/{token}` (no `Expires` — browser-session
lifetime; only the SHA-256 hash of the secret is stored). Later
contributions under a claimed name must present the matching cookie:

| Situation | Result |
|---|---|
| Claimed name, no cookie | `403 author_claimed` |
| Cookie present, `author_name` differs from the session's | `403 author_mismatch` |
| Unknown/garbage cookie value | `403 invalid_session` |
| Edit/delete without any cookie | `403 session_required` |

Session enforcement follows the share's **current** expiration (the share
middleware runs first): an owner `PATCH` that extends the expiration revives
existing sessions; an expired share answers `410 share_expired` regardless of
cookies.

| Method & path | Tier required | Body | Result |
|---|---|---|---|
| `POST /s/{token}/photos/{photo_id}/comments/{comment_id}/edit` | `comment` or `comment+rate` | `{"body"}` | `200 {"id", "revision"}` — own comments only, revision + 1, author/`created_at` preserved; tombstoned comments → `404` |
| `POST /s/{token}/photos/{photo_id}/comments/{comment_id}/delete` | `comment` or `comment+rate` | — | `200 {"id", "deleted": true}` — own comments only; sets the tombstone flag (recoverable by the owner) |
| `POST /s/{token}/photos/{photo_id}/ratings/{rating_id}/delete` | `comment+rate` | — | `200 {"id", "deleted": true}` — own ratings only; sets the `hidden` flag |
| `POST /s/{token}/photos/{photo_id}/color-tags/{tag_id}/delete` | `comment+rate` | — | `200 {"id", "deleted": true}` — own color tags only; sets the `hidden` flag |

All lifecycle routes are POST so no-JS HTML forms can use them. Editing a
rating or color tag is re-POSTing to the create endpoint with the session
cookie (the upsert increments the revision). **Response shape:** form-encoded
requests get `303 See Other` with `Location` back to the detail page (the
no-JS browser flow); JSON requests keep the JSON responses above. Deletes are
tombstones/hidden flags, never hard deletes; hidden and tombstoned rows are
excluded from gallery rendering and from `contribution_counts`. Re-POSTing a
rating/color tag after deleting it does not revive the hidden row — only the
owner can unhide (moderation, M3 slice 4). Guest lifecycle actions are
audit-logged (`comment.edit`, `comment.delete`, `rating.delete`,
`color_tag.delete`, guest actor = null). The detail page renders edit/delete
forms only on the session author's own comments.

## M4 collaboration & sync (projects, change log, file requests)

All endpoints below are authenticated with the bearer API key. **Authorization
convention:** project-scoped endpoints check membership per request —
non-members and missing projects are indistinguishable (`404 not_found`, no
existence leak), and authorization runs before body validation. Membership is
**per user** (desktop-client-support H1): all of a user's device keys share
access, so a member's second computer sees and can open the project; the
project owner's user is implicitly a member via ownership. Owner-only
endpoints additionally verify ownership. All mutations are audit-logged.

**Ended memberships (desktop-client-support H8):** a former member (removed,
left, or member of a deleted project) gets `403` with code `membership_ended`
on project requests instead of `404` — the only answer that tells a client its
access has ended (and the only one that may authorize deleting received
files); strangers still get `404`, and re-invitation restores normal answers.
See [versioning.md](versioning.md#documented-exceptions-desktop-client-support-h8)
and ADR-013.

**Hub-owner distinction (desktop-client-support H1):** the first enrolled user
is the Hub owner; users created by invitation join are not. Creating projects,
collections, and shares, and `GET /audit`, are **Hub-owner only** — non-owner
keys get `403 forbidden`. Non-owner users may still use `/pairing-codes` and
`/pair`, but only to pair more computers with themselves.

### Projects & invitations

| Method & path | Access | Purpose |
|---|---|---|
| `POST /api/v1/projects` | **Hub owner** | Create a project `{"name","original_sync_enabled","file_cache_ttl_seconds","propagate_file_deletion"}` → 201. `original_sync_enabled` defaults to `false` (OQ-1: opt-in per project); `propagate_file_deletion` defaults to `false` (H8: opt-in deletion propagation, ADR-013); `file_cache_ttl_seconds` is **deprecated** (H8) — accepted but ignored, responses always return `null` |
| `GET /api/v1/projects` | any active key | List my projects (owned + collaborated via any of my keys; deleted excluded) |
| `GET /api/v1/projects/{id}` | member | Project settings + collaborator list (key id, label, display name, added_at) |
| `PATCH /api/v1/projects/{id}` | owner | Update name/settings (unset fields keep values; at least one of `name`, `original_sync_enabled`, `file_cache_ttl_seconds`, `propagate_file_deletion` required). `propagate_file_deletion` (H8) is owner-only and audit-logged with details; the deprecated `file_cache_ttl_seconds` is accepted but ignored (a PATCH carrying only it is an accepted no-op) |
| `DELETE /api/v1/projects/{id}` | owner | Soft-delete: writes a project-level **tombstone change record**, revokes all memberships, in one transaction → 204. No client files are touched |
| `POST /api/v1/projects/{id}/invite-codes` | owner | Create a single-use, 15-minute invite code → `{"code","expires_in_seconds"}`; shown once, SHA-256 hashed at rest, attempt-limited (5). Optional JSON body `{"role":"view"\|"comment+rate"\|"edit"}` (Content-Type: application/json) sets the role the code grants; no JSON body grants `edit` |
| `POST /api/v1/projects/invitations/redeem` | any active key | `{"code"}` → `{"project_id"}`; the key's user becomes a collaborator. Invalid/expired/used/limit codes → `403 invalid_code`; owners and existing members cannot redeem (code not consumed). A former member re-redeeming revives their ended membership |
| `GET /api/v1/projects/{id}/collaborators` | member | List active collaborators (ended memberships are excluded) |
| `DELETE /api/v1/projects/{id}/collaborators/{key_id}` | owner | Remove a collaborator, effective immediately, **for the whole user** (all their keys) → 204; the owner's own keys cannot be removed; already-synced changes remain attributed. The membership row is kept with `ended_at` set (record, not delete) |
| `PATCH /api/v1/projects/{id}/collaborators/{key_id}` | owner | Change a member's role `{"role":"view"\|"comment+rate"\|"edit"}` for the **whole user** → 204; the owner's role cannot be changed (`400`); non-owners get `404`. Audit: `project_collaborator_role_changed` |
| `DELETE /api/v1/projects/{id}/membership` | member | Leave the project (whole user) → 204; the owner gets `400`; non-members get `404`. Audit: `project_member_left` |
| `PATCH /api/v1/identity/display-name` | any active key | `{"display_name"}` (≤ 100 chars, empty clears) — snapshotted onto change records at write time for attribution (COLLAB-03) |

**Member roles (desktop-client-support H3).** Every membership and invite
code carries a role: `view`, `comment+rate`, or `edit` (existing rows
`edit`). The project owner always has all rights. Project responses carry
the caller's effective `role` (`"owner"` or the membership role), and the
collaborator list carries each member's `role`.

| Capability | `view` | `comment+rate` | `edit` |
|---|---|---|---|
| Pull, snapshot, events, request + download files | yes | yes | yes |
| Push `comment`, `rating`, `color_tag` | no | yes | yes |
| Push `photo` (incl. deletion), `keyword`, `metadata_field`, `edit_graph`, `project` | no | no | yes |
| Upload requested files (fulfill a file request) | no | no | yes |

The role is checked **at push time**, so offline changes made before a
downgrade are refused; a disallowed change gets the per-change result
`{"status":"forbidden","id":…}` and the rest of the batch still processes.

### Change log & sync

Changes are append-only records with a client-generated globally unique `id`
(idempotent push dedup), a Hub-assigned `seq` (sync cursor + delivery order),
stable `record_id`, `record_type` (`photo\|comment\|rating\|color_tag\|keyword\|metadata_field\|edit_graph\|project`),
optional `field` (null = record-level), `revision`, author `client_timestamp`
(device UTC clock, stored unmodified), `schema_version`, opaque `payload`
JSON, and a `tombstone` flag. Every record carries `author_key_id` and an
`author_display_name` **snapshot** taken at write time, plus a `delete_files`
flag (H8, ADR-013): the Hub stamps accepted **photo tombstones** with the
project's `propagate_file_deletion` value **at accept time** (client-sent
values are ignored; all other changes and all pre-existing records keep
`false`; changing the setting later never alters earlier changes). The flag
is returned in pull and snapshot responses and applies only to files a
member received from others — a member who added a photo keeps their own
original (client-enforced). Received files are otherwise kept indefinitely;
the deprecated `file_cache_ttl_seconds` no longer expires anything.

| Method & path | Access | Purpose |
|---|---|---|
| `POST /api/v1/projects/{id}/changes` | member | Push a batch `{"base_cursor","changes":[...]}` (1–500) → `{"results":[...],"cursor"}`. Body over `HUB_MAX_PUSH_BYTES` (default 32 MiB) → `413 too_large` with the limit in the message. Per-change results in request order: `accepted` (with `seq`), `duplicate` (retry of an existing change id), `conflict` (server changed the same record+field since `base_cursor` — **not stored**; resolution flows arrive with M5), `invalid` (validation message), `forbidden` (the pusher's role does not allow that record type — **not stored**, the rest of the batch still processes; H3) |
| `GET /api/v1/projects/{id}/changes?since=<cursor>&limit=<n>` | member | Pull changes with `seq > since` in delivery order (limit default 500, max 1000) → `{"changes":[...],"cursor","pending_file_requests":[...]}`. Advance the cursor only after applying; interrupted syncs resume from the last consistent cursor |
| `GET /api/v1/projects/{id}/snapshot` | member | Baseline sync: the complete change log + current cursor for a first sync; the client folds it into full project state |

**Conflict detection (M4 = detection only).** Push processing is two-phase:
phase 1 validates, dedups, and conflict-checks every change against the
pre-push state (so changes within one batch never conflict with each other);
phase 2 inserts accepted changes in one transaction. A conflict is a server
change to the same `(record_id, field)` with `seq > base_cursor` (null fields
compare equal to null). Concurrent changes to different fields or records
merge without user involvement. Conflicting changes stay local to the client
until M5's resolution dialog (overwrite server / stay out of sync / load from
server).

### File requests (store-and-forward, ADR-011)

Flow: requester creates a pending request → pull responses surface it to
syncing members → any member holding the file uploads it → the requester
downloads it → the Hub deletes the relay copy. Requests **queue until a
holder comes online** (OQ-8c); authorization is **collaborators-only**
(OQ-8a); download is **requester-key-only**.

| Method & path | Access | Purpose |
|---|---|---|
| `POST /api/v1/projects/{id}/file-requests` | member | `{"record_id","file_kind"}` (`original` default, or `rendition`) → 201 pending request |
| `GET /api/v1/file-requests/{id}` | requester or owner | Status: `pending\|ready\|delivered\|cancelled` with timestamps |
| `PUT /api/v1/file-requests/{id}/file` | member (holder), **edit role** | Upload file bytes (raw body, `application/octet-stream`); stores the relay copy under `relay/` and marks ready → updated request. Empty → 400; over `HUB_MAX_FILE_RELAY_BYTES` (default 512 MiB) → `413 too_large`; not pending → `409 not_pending`; role below `edit` → `403 forbidden` (H3) |
| `GET /api/v1/file-requests/{id}/file` | requester key only | Download bytes when ready; `409 not_ready` while pending; `404` once delivered/cancelled. Marks delivered and **deletes the relay copy** after reading |
| `DELETE /api/v1/file-requests/{id}` | requester or owner | Cancel (pending or ready) and purge the relay copy → 204 |

Relay copies live under `<data>/relay/` on the same storage root as
renditions. Housekeeping (startup + periodic, server binary) cancels stale
pending or never-downloaded ready requests older than
`HUB_FILE_REQUEST_TTL_SECONDS` (default 7 days) and purges their relay copies,
bounding Hub disk usage. Client-side cache-TTL enforcement (OQ-8b) is
Lumenark-app scope; project entries stay re-fetchable after TTL expiry
(OQ-8d) — a new request for the same `record_id` is always accepted from a
member. The **first upload wins**: a second upload while not pending gets
`409 not_pending`. Open event streams are hinted on creation
(`file_requested`, to edit-role members except the API key that created the
request — the requester's other keys are notified, H11) and
fulfillment (`file_ready`, to the requester only) — see
[Change notifications](#change-notifications-sse-hint-channel) (H5).

## M5 conflict resolution

M4 detects conflicts; M5 adds the Hub-side contract for the user-confirmed
resolution outcomes (the dialog itself is Lumenark-app scope). Decisions
OQ-9…OQ-13 (2026-12-27) are recorded in `requirements.md` §7.

**Overwrite server (OQ-9).** The client re-pushes the conflicting change with
an extra field `"resolution": "overwrite"` on the change object. When the
change would conflict, the Hub stores it anyway as a **resolution change
record** (the `resolution` column is set to `'overwrite'`), audit-logs
`conflict.resolve`, and it propagates to all clients on their next pull —
pull/snapshot change records carry the `resolution` field (`null` for ordinary
changes). "Resolve all" is one batch push with the marker on each conflicting
change. A marker on a change that would *not* conflict stores normally (no
marker stored, no resolution audit). Any other `resolution` value is rejected
per-change as `invalid`. Retries of a resolution push dedup as usual.

**Load from server / stay out of sync (OQ-10, OQ-13).** These outcomes store
no changes, so the client reports them for the audit log:

| Method & path | Access | Purpose |
|---|---|---|
| `POST /api/v1/projects/{id}/resolutions` | member | `{record_id, field?, outcome, base_cursor?}` with `outcome` ∈ `load_from_server` \| `stay_out_of_sync` → 204. Writes only a `conflict.resolve` audit entry — no change record, nothing propagates. `"overwrite"` is rejected here (400) — it goes through the push marker. `field` ≤ 200 chars; `base_cursor` ≥ 0 when present and is copied into the audit details |
| `GET /api/v1/projects/{id}/audit` | member | Project-scoped audit view: the project's entries (lifecycle actions plus conflict detections and resolutions), newest first, limit 100, same row shape as the global `GET /api/v1/audit` (which also includes the additive `details` field) |

**Audit model (OQ-11).** Conflict state stays stateless — conflicts are
recomputed from the change log on each push, so a deferred ("stay out of
sync") change re-presents as a conflict on the client's next push attempt
with no Hub-side flag. Two audit actions, both targeting the project id with
structured `details`:

- `conflict.detected` — every conflicting push rejection (details:
  `project_id`, `record_id`, `field`, `rejected_change_id`, `server_seq`,
  `server_revision`, `server_author_key_id`, `reporter_display_name`)
- `conflict.resolve` — every resolution (details: `project_id`, `record_id`,
  `field`, `outcome` ∈ `overwrite` \| `load_from_server` \| `stay_out_of_sync`,
  `resolver_key_id`, `resolver_display_name`; overwrites additionally carry
  `resolved_change_id`, `resolved_seq`, and the superseded server
  `superseded_server_seq` / `superseded_server_revision` /
  `superseded_server_author_key_id`; reports may carry `base_cursor`)

The project audit view therefore lists each conflict and its chosen outcome,
as the sync spec's audit scenario requires. The report endpoint does not
validate that a reported outcome matches a real detected conflict (audit is
attribution, not enforcement — approved open point 3).

## Change notifications (SSE hint channel)

`GET /api/v1/events` opens a **Server-Sent Events** stream on which the Hub
sends **hints** that something changed — so a client can pull immediately
instead of waiting for its next scheduled sync. Added by the
change-notifications change; extended with per-audience event kinds by
desktop-client-support H5; additive per [versioning.md](versioning.md).

| Method & path | Access | Purpose |
|---|---|---|
| `GET /api/v1/events` | bearer | Long-lived SSE stream, one multiplexed stream per API key, carrying content-free hints (change-log growth, file requests, membership changes, share feedback) for the audiences described below |

**Hints, not data.** Events carry the project id and a sequence number —
never change payloads. The client responds by pulling
(`GET /api/v1/projects/{id}/changes?since=<cursor>`), exactly as without
the channel; the change log stays authoritative and conflict
detection/resolution is untouched. Hints are **best-effort**: a missed hint
costs nothing because the next regular pull retrieves everything, and pull
behavior is identical whether or not any stream is open.

**Event format** (SSE `event:`/`data:` lines; `data` is JSON):

```
event: head
data: {"project_id":"<uuid>","seq":<n>}

event: changes
data: {"project_id":"<uuid>","seq":<n>}

event: file_requested
data: {"project_id":"<uuid>","request_id":"<uuid>"}

event: file_ready
data: {"project_id":"<uuid>","request_id":"<uuid>"}

event: membership
data: {"project_id":"<uuid>"}

event: feedback
data: {"share_id":"<uuid>"}
```

- `head` — sent once per joined project right after the stream opens: the
  current head seq of that project's change log. A reconnecting client
  compares each `head.seq` with its stored cursor and pulls if behind,
  which covers hints missed while disconnected. Also sent when membership
  gains a project (within one heartbeat interval).
- `changes` — sent when a change record is appended to a project's log
  (push, project-deletion tombstone); `seq` is the new head.
- `file_requested` (H5, H11) — a member created a file request. Audience:
  project members with the **edit** role (the owner counts), **except the API
  key that created the request** — the requester's other keys (same user,
  other computers) **are** notified, so a holder of the file knows someone
  needs it.
- `file_ready` (H5) — a file request was fulfilled. Audience: **only the
  requester's user**, so their client can download.
- `membership` (H5) — the user's own membership in a project was added,
  removed, left, or changed role. Audience: **only the affected user** —
  this is the hint that tells a client its access changed (the
  authoritative answer remains the API: `403 membership_ended` after
  removal, per H8).
- `feedback` (H5) — a guest contributed to a share (comment, rating,
  color tag, comment edit). Audience: **only the share owner's user**.
- Heartbeat — SSE comment lines (`: ping`) about every 20 seconds keep
  proxies and NAT state tables from dropping idle streams.

All hints are **content-free**: ids only, never payloads. Audiences are
per **user**, not per key, so all of a user's open streams (any of their
devices) receive their hints; membership and roles are re-checked at send
time, so removals and downgrades take effect immediately.

**Authorization.** The stream uses the same bearer auth as REST; every
hint is filtered by its audience (above) at send time — project hints only
go to users who currently collaborate on that project (membership
re-checked, so removals take effect immediately), and user-targeted hints
(`file_ready`, `membership`, `feedback`) only to the affected user. A
non-collaborator never receives hints — or project ids — for projects it
cannot sync. Opening and closing a stream is audit-logged
(`events.connect` / `events.disconnect`).

**Limits.** The stream is one long-lived request, so it is exempt from the
per-minute request limiter; instead, concurrent streams per API key are
capped (default 4, `HUB_MAX_EVENT_STREAMS_PER_KEY`) with `429
too_many_streams` beyond the cap. Behind a reverse proxy, see
[docs/deployment.md](deployment.md) — nginx needs `proxy_buffering off` for
this location.
