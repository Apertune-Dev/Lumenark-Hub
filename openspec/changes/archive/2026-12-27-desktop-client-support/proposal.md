# Desktop Client Support — Proposal

## Why

The Lumenark desktop client cannot be built against the current Hub. Eight findings
(H1–H8), each verified against the current code at `4d38b7a`, block or degrade the
client experience:

- **H1 — Invited people need their own identity.** Project invite redemption requires
  an active key, but keys only come from `/enroll` (first key), `/pair` (same user),
  and `/recover`. Nobody else can ever join a project. Additionally `GET /audit`
  returns the whole Hub's log to any active key (security), and membership is stored
  per key while project listing works per user, so a member's second computer sees a
  project and then gets 404.
- **H2 — Rate limits.** `HUB_RATE_LIMIT_PER_MIN` (default 10) applies per peer IP to
  all API routes except `/events`, even with a valid key; behind a proxy all clients
  share one bucket, and one synced edit costs ~4 requests.
- **H3 — Roles.** Every project member can change everything.
- **H4 — Push size.** `POST /projects/{id}/changes` falls under axum's default 2 MiB
  body limit; edit graphs with painted masks can be larger.
- **H5 — Events.** `GET /events` reports only change-log growth, so file transfers and
  gallery feedback still need polling.
- **H6 — Replaced gallery pictures.** Renditions are served `immutable` for a year, so
  visitors keep seeing the old picture after replacement; an old WebP also hides a
  newly uploaded JPEG.
- **H7 — Recovery code.** `/recover` consumes the code and returns only the key id; a
  second loss of all keys locks the owner out permanently.
- **H8 — Files on members' computers.** ADR-011's cache TTL (default 1 day) contradicts
  the owner's new decision that received files are never deleted automatically.

## Owner decisions (already made — binding for this change)

- Project members have the roles **View**, **Comment and rate**, or **Edit**
  (stored values `view`, `comment+rate`, `edit`).
- Gallery visitors keep the existing tiers `read`, `comment`, `comment+rate`.
- The desktop client shares originals in projects by default and sets
  `original_sync_enabled` after the owner confirms; the Hub's own default stays
  `false`. Galleries only get renditions.
- Files that members received are never deleted automatically on their computers. The
  only exception is a project setting, off by default (`propagate_file_deletion`):
  when on, a photo one member deletes is also deleted on the others' computers.
- After access to a project was removed on the server, the client without access can
  delete the files it received — only on the explicit `membership_ended` answer.
- HTTPS only, except on the same computer (unchanged).

## What Changes

- **H1** — public `POST /api/v1/projects/invitations/join` (code + new key → new user,
  membership, audit, one transaction); `users.is_hub_owner`; owner-only project /
  collection / share creation and `GET /audit` (same PR as join); membership checked
  **by user** everywhere (requests, events, removal); `DELETE /projects/{id}/membership`
  to leave (owner gets 400); ended memberships kept as records instead of deleted rows.
- **H2** — with a valid key, rate-limit **by key** (`HUB_KEY_RATE_LIMIT_PER_MIN`,
  default 600); without a valid key including failed authentication, per IP (default
  10); separate buckets so failures never block valid keys from the same address;
  `X-Forwarded-For` still ignored; `Retry-After` seconds on every 429.
- **H3** — `role` (`view` / `comment+rate` / `edit`) on collaborators and invite codes
  (existing rows `edit`); owner always has all rights; role checked at push time with
  per-change `{"status":"forbidden","id":…}` results; `PATCH
  /projects/{id}/collaborators/{key_id}` (owner only, whole user); roles returned with
  projects and collaborators.
- **H4** — the push route gets its own body limit (`HUB_MAX_PUSH_BYTES`, default
  32 MiB); above it, `413 too_large` with the limit in the message.
- **H5** — more hint events on `GET /events`: `file_requested`, `file_ready`,
  `membership`, `feedback`, each with a defined audience; hints without content;
  pulling stays authoritative. (First-upload-wins 409 on file requests already
  exists — verified; tests still required.)
- **H6** — rendition URLs carry `?v=<first 16 hex of sha256>`; only the current value
  gets `immutable`, all others `no-cache` (old links keep working); uploading one
  format removes the other format of that photo.
- **H7** — `/recover` also creates and returns a new `recovery_code` in the same
  transaction; new owner-only `POST /recovery-code` replaces the active code; both
  audited without logging the code.
- **H8** — no file expiration: the collaboration spec's "Collaboration File Cache
  TTL" requirement is removed; `file_cache_ttl_seconds` is deprecated (accepted,
  ignored, always returned `null`); new project setting `propagate_file_deletion`
  (default `false`, owner-only, audit-logged); the Hub stamps accepted photo
  tombstones with `delete_files` from the setting at that moment (client-sent values
  ignored; returned in pull/snapshot); former members and members of deleted projects
  get `403 membership_ended` instead of `404` (strangers still 404; re-invite
  restores normal answers); a new ADR replaces ADR-011 points 1 and 3.

## Findings verification (against `4d38b7a`, current `main`)

All eight findings confirmed in code. Two nuances recorded for apply: the
first-upload-wins `409` on file requests **already exists**
(`upload_file_request_file` rejects non-`pending` requests) — H5 keeps it and adds
tests; pairing already attaches new keys only to the code creator's user, so H1's
"pair only with themselves" constraint is already satisfied — tests still required.

## Scope split

- **This repository (Hub):** all of H1–H8 — routes, migrations, middleware, events,
  specs, ADRs, docs.
- **Lumenark repository (desktop client):** consuming the new contract — join flow,
  role-aware UI, pull-on-event, `delete_files` handling, `membership_ended` handling,
  recovery-code rotation. Specified in Lumenark's own OpenSpec process.

## Not part of this (per the task)

Merging edits, encryption that hides data from the server's operator, listing or
renaming collections, changing the metadata of published photos, compacting the
change log.

## Open points (owner review before merge)

1. **Version:** bump the workspace version to **0.2.0** at the finale (recommended —
   H8 changes behavior for former members (404 → 403 `membership_ended`) and
   deprecates `file_cache_ttl_seconds` responses to `null`, which is more than
   additive under `docs/versioning.md`; H8's explicit exception covers the
   `membership_ended` answer). The final report to the Lumenark client will name the
   version containing these changes.
2. **Joined users' key loss:** the specified `join` response is `{"key_id",
   "project_id"}` — no recovery code. A joined user who loses all keys can only be
   re-invited. Recommended: keep the response shape as specified and document
   re-invite as the recovery path; alternative: also return a `recovery_code`.
3. **Milestone recording:** per the M7 precedent the finale adds a milestone row —
   numbering to confirm at finale (release-automation may take M8; this change would
   be M9).
4. **Interaction with open PR #56** (release automation slice 1): both touch
   `docs/versioning.md`; slices will rebase/merge carefully. No design conflict.
