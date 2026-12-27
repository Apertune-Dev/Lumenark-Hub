# Tasks: M2 — Web gallery

Ordered checklist. Rules from AGENTS.md apply: no task is checked off before its
verification passes; every new dependency needs a license-review entry in
`docs/dependencies.md` first; migrations are append-only; all five checks
(`fmt`, `clippy -D warnings`, `cargo test` with `DATABASE_URL`, `check_docs.py`,
python unittests) must be green before each PR.

## Decisions and licenses

- [x] Owner approves this change; draft ADRs 009 (server-rendered templates) and 010
  (filesystem rendition storage) flip to Accepted; OQ-2/OQ-3/OQ-6 notes in
  `docs/requirements.md` §7 and `docs/roadmap.md` are updated to Decided
- [x] License review for the chosen template engine (maud or askama) recorded in
  `docs/dependencies.md` against its published `.crate` manifest
  (maud 0.28.0 + maud_macros 0.28.0, both MIT OR Apache-2.0; askama 0.16.1
  evaluated as license-compatible but not chosen)
- [x] If Hub-side dimension validation is implemented: license review for the `image`
  crate recorded the same way (otherwise mark this task done as "not used")
  — **not used**: dimensions are client-declared query parameters (ADR-010);
  no `image` crate was added

## Data model and storage

- [x] Append-only migration `20261227000103_web_gallery.sql` (design §2 tables) +
  sqlx queries + integration tests against real PostgreSQL
- [x] `RenditionStore` trait + filesystem implementation (`HUB_DATA_DIR`) + unit tests
  (in the new `lumenark-hub-storage` crate)

## Signed owner API

- [x] Collections and photos endpoints (create collection, add photo metadata)
- [x] Rendition upload endpoint with magic-byte and size validation, SHA-256, storage
- [x] Share endpoints: create (token shown once, hashed at rest), list, revoke;
  audit-log entries for create/revoke

## Public gallery

- [x] Share-resolution middleware: 404 unknown/revoked, 410 expired, token hashing
- [x] Grid view with pagination + lazy loading (≥1,000 photos usable)
- [x] Detail view: rendition, filtered metadata (GPS off by default), comment thread
  oldest first
- [x] Rendition serving with immutable cache headers + ETag/304
- [x] Accessibility pass: keyboard-only walkthrough, alt text, contrast checklist
  (all interactions are native links; every image has alt text from
  title/caption; focus-visible outlines; colors verified ≥ WCAG AA contrast:
  body 16:1, links 7:1, muted 6:1 on white)

## Guest contributions

- [x] Comment endpoint with display-name validation and tier enforcement (`comment+`)
- [x] Rating and color-tag endpoints with tier enforcement (`comment+rate`), upsert
  per author
- [x] Direct-API enforcement tests: `read` share gets 403 on every contribution route
- [x] Stricter rate limiting on public contribution routes (per IP + token, default
  30/min, `HUB`-independent `with_contribution_limit` override for tests)

## Verification and docs

- [x] End-to-end HTTP tests with real signatures: upload → share → guest views →
  guest comments → expired (410) → revoked (404) — plus the complete
  owner-to-guest journey in `tests/journey.rs` and a live smoke test against
  the real binary (fresh PostgreSQL, filesystem storage, CLI-signed requests)
- [x] `docs/api.md` extended with the gallery/share/contribution endpoints;
  `docs/roadmap.md` M2 row updated
- [x] All five checks green; change archived to
  `openspec/changes/archive/2026-12-27-m2-web-gallery/` and roadmap M2 row set to Done
