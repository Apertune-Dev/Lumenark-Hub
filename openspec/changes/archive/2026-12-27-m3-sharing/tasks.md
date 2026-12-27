# Tasks: M3 — Sharing management & contribution lifecycle

Ordered checklist. Rules from AGENTS.md apply: no task is checked off before its
verification passes; migrations are append-only; all five checks (`fmt`,
`clippy -D warnings`, `cargo test` with `DATABASE_URL`, `check_docs.py`, python
unittests) must be green before each PR.

## Decisions (recorded with this proposal)

- [x] Owner confirms scope (full Hub-side spec scope) and open points 1–5;
  OQ-4/OQ-5/OQ-6/OQ-7 decisions recorded in `docs/requirements.md` §7, the
  roadmap, and the decisions index; sharing-spec OQ-5 parenthetical updated

## Data model

- [x] Append-only migration `20261227000104_m3_lifecycle.sql` (design §6:
  photos.removed_at, ratings/color_tags id + hidden, guest_sessions) + sqlx
  queries + integration tests against real PostgreSQL

## Share management

- [x] `PATCH /api/v1/shares/{id}` (tier, expiration; future-only validation;
  audit `share.update`)
- [x] `GET /api/v1/shares` extended with contribution counts (visible only)

## Guest session & lifecycle

- [x] Guest session issuance on first contribution (hashed secret, session
  cookie HttpOnly/SameSite=Lax, row expires with the share)
- [x] Display-name claiming: contributions under a claimed name require the
  matching session (403 otherwise)
- [x] Guest comment edit (revision + 1, author/created_at preserved) and delete
  (tombstone); rating/color-tag edit via upsert with session check; delete via
  hidden flag
- [x] Form-encoded requests answered with 303 redirect to the detail page;
  JSON clients keep JSON

## Owner moderation

- [x] `GET /api/v1/shares/{id}/contributions` (all kinds, incl. hidden, with
  ownership check)
- [x] `PATCH /api/v1/contributions/{kind}/{id}` hide/unhide with audit entries

## Photo removal

- [x] `DELETE /api/v1/photos/{id}` (soft remove, idempotent, audit
  `photo.remove`)
- [x] Gallery grid/detail/rendition/contribution routes 404 on removed photos

## Verification and docs

- [x] End-to-end HTTP tests per design §9 (share PATCH enforcement, counts,
  session issuance, name-claim 403, guest edit/delete, moderation, photo
  removal, 303 redirects) + M3 journey test
- [x] Live smoke test against the real binary (cookie flow included)
- [x] `docs/api.md` extended; roadmap M3 row updated on completion
- [x] All five checks green; change archived to
  `openspec/changes/archive/2026-12-27-m3-sharing/` and roadmap M3 row set to
  Done
