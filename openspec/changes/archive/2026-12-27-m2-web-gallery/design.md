# Design: M2 — Web gallery

Companion to [proposal.md](proposal.md). Section numbers are referenced from the
proposal and tasks. Builds on the M1 server (axum, PostgreSQL via sqlx, ed25519-v1
signed-request auth, governors rate limiting, JSON error format).

## 1. Goals and non-goals

**Goals:** owner uploads web-sized renditions and creates share links; guests browse
and contribute in a browser according to the share's permission tier; originals never
reach the Hub; every rule is enforced server-side.

**Non-goals:** desktop Share dialog (Lumenark-side), contribution moderation lifecycle,
catalog feedback sync, notifications, downloads/watermarking, original-file storage,
Hub-side transcoding, S3 storage (trait placeholder only).

## 2. Data model (append-only migration `20261227000103_web_gallery.sql`)

New tables (all IDs UUIDv7-style generated app-side, UTC timestamps):

- `collections` — `id`, `owner_user_id` (FK users), `name`, `created_at`.
- `photos` — `id`, `collection_id` (FK), `title`, `caption`, `capture_time`
  (timestamptz, nullable), `metadata` (jsonb, as uploaded), `created_at`.
- `renditions` — `id`, `photo_id` (FK), `format` (`jpeg`|`webp`), `width`, `height`,
  `byte_size`, `sha256`, `storage_key`, `created_at`; unique `(photo_id, format)`.
- `shares` — `id`, `collection_id` (FK), `token_hash` (unique; SHA-256 of the link
  token, never the token itself), `tier` (`read`|`comment`|`comment+rate`),
  `expires_at` (timestamptz, UTC), `revoked_at` (nullable), `allow_location`
  (bool, default false), `metadata_visibility` (jsonb allow-list, default `{}`),
  `created_at`.
- `comments` — `id`, `share_id` (FK), `photo_id` (FK), `author_name`, `body`,
  `created_at`, `revision` (default 1), `tombstone` (default false). Guest comments
  are per-author annotations (ADR-007); merging into the owner's catalog thread is
  M3/M4 scope.
- `ratings` — `share_id`, `photo_id`, `author_name`, `value` (1–5), `revision`,
  `updated_at`; unique `(share_id, photo_id, author_name)`.
- `color_tags` — `share_id`, `photo_id`, `author_name`, `color`, `revision`,
  `updated_at`; unique `(share_id, photo_id, author_name)`.

Migrations are append-only per ADR-002/AGENTS.md; this change only adds files.

## 3. Rendition pipeline

- `POST /api/v1/collections` (signed) → create collection.
- `POST /api/v1/collections/{id}/photos` (signed, JSON metadata) → photo record.
- `PUT /api/v1/photos/{id}/rendition?format=webp` (signed, raw body = image bytes) →
  validate magic bytes (JPEG `FF D8 FF`, WebP `RIFF....WEBP`) and configured maximum
  byte size (`HUB_MAX_RENDITION_BYTES`, default 10 MiB); compute SHA-256; store via
  `RenditionStore`; insert rendition row. The signature's body hash (M1 design §4)
  covers the binary body, so uploads are integrity-protected end to end.
- `RenditionStore` trait: `put(key, bytes)`, `get(key)`, `exists(key)`; filesystem
  implementation rooted at `HUB_DATA_DIR` (default `./var`), layout
  `renditions/<collection_id>/<photo_id>.<format>` (ADR-010). The trait is
  object-safe (boxed futures) so the app can hold `Arc<dyn RenditionStore>` and
  tests can substitute an in-memory store. Applied in slice 1: the trait and the
  filesystem implementation live in the new `lumenark-hub-storage` crate; the
  dependency direction extends to `app → api → identity → db → storage → core`.
- Dimension validation (≤2048 px long edge) is checked client-side by the rendering
  app; Hub-side verification via the `image` crate is optional and requires a license
  review before use (task in tasks.md).
- Serving: `GET /s/{token}/renditions/{photo_id}.{format}` streams bytes with
  `Cache-Control: public, max-age=31536000, immutable` and `ETag: <sha256>`;
  conditional requests return 304.

## 4. Share backend

- `POST /api/v1/shares` (signed): `{collection_id, tier, expires_at, allow_location,
  metadata_visibility}` → generates a 256-bit random token, stores only its SHA-256,
  returns the link `/s/{token}` **once** (like M1 recovery codes).
- `GET /api/v1/shares` (signed) → list own shares (without tokens).
- `DELETE /api/v1/shares/{id}` (signed) → revoke (`revoked_at = now()`, immediate).
- Public resolution middleware for `/s/{token}` routes: hash token → look up share →
  unknown or revoked → **404** (do not leak existence); expired → **410 Gone**;
  otherwise attach the share to the request extensions. Every gallery and contribution
  route runs behind this middleware; tier checks are per-route (design §6).
- Share creation/revocation write audit-log entries (reuse M1 audit log).

## 5. Gallery rendering (ADR-009)

- `GET /s/{token}` — grid view: all photos of the share's collection that have a
  rendition, paginated (`?page=`, 100 per page) plus native `loading="lazy"` images,
  so ≥1,000-photo shares stay usable. Each cell links to the detail view.
- `GET /s/{token}/photos/{photo_id}` — detail view: the rendition, available metadata
  (title, caption, capture time; GPS/location only when `allow_location` and the
  field is in `metadata_visibility`), and the comment thread oldest first with author
  display name and UTC creation time.
- Templates auto-escape; alt text comes from title/caption (fallback: "Photo
  <n> of <total>"). Semantic HTML, visible focus styles, sufficient contrast;
  all interactions are native links/forms (keyboard operable without JavaScript).
- Unknown photo within a valid share → 404; photo outside the share's collection →
  404 (no cross-share leakage).

## 6. Guest contributions and tier enforcement

Public routes (all behind share resolution + per-IP rate limiting, stricter than M1
auth routes):

- `POST /s/{token}/photos/{photo_id}/comments` — tier `comment` or `comment+rate`;
  JSON `{author_name, body}`; `author_name` 1–80 chars, `body` 1–2000 chars.
- `POST /s/{token}/photos/{photo_id}/ratings` — tier `comment+rate` only;
  `{author_name, value 1–5}`; upsert per (share, photo, author_name).
- `POST /s/{token}/photos/{photo_id}/color-tags` — tier `comment+rate` only;
  `{author_name, color}` from a fixed palette.

Enforcement is server-side on every request: a `read` share receives **403** for any
contribution attempt, whether via the UI or a direct API call (web-gallery spec
scenario). The UI only renders forms the tier allows, but the API is authoritative.
No cookies or ambient authority: the link token is the only credential, so CSRF does
not apply; input is validated and template-escaped (XSS).

## 7. Accessibility

Keyboard-only operability (native links/forms, logical focus order), text alternatives
for every photo, contrast meeting WCAG AA, and page titles/headings that describe the
view. Verified with a checklist task before the change is archived.

## 8. Security notes

- Tokens: 256-bit random, SHA-256 hashed at rest; links are bearer credentials —
  deployment docs (M6) must state TLS requirement for non-localhost use.
- Originals: the Hub has no endpoint that accepts or serves original files; rendition
  validation rejects non-JPEG/WebP bytes.
- GPS/location: stripped from gallery serialization unless the owner explicitly
  enabled it per share (default off).
- Rate limits: public gallery/contribution routes get a dedicated, stricter limiter
  (per IP + token for contributions) to blunt spam and scraping.
- Audit: share create/revoke and contribution posts are audit-logged.

## 9. Configuration additions

`HUB_DATA_DIR` (default `./var`), `HUB_MAX_RENDITION_BYTES` (default 10485760),
`HUB_GALLERY_PAGE_SIZE` (default 100). Existing M1 variables unchanged.

## 10. Dependencies

No new third-party dependencies for storage: the `lumenark-hub-storage` crate uses
only already-approved workspace crates (tokio, thiserror, uuid). The db crate gains
the sqlx `json` feature (serde_json integration for JSONB columns; both crates
already approved and recorded in `docs/dependencies.md`). Candidates requiring
license review before use: template engine (**maud** or **askama** — final pick at
implementation), optional **image** crate for dimension validation. Each needs an
entry in `docs/dependencies.md` verified against its published `.crate` manifest per
`docs/licensing.md` before its task is checked off.

## 11. Testing strategy

- db: migration + query integration tests against real PostgreSQL (sqlx::test pattern
  from M1).
- identity/api: share creation, token hashing, expiration and revocation enforcement,
  tier enforcement on direct API calls, rendition upload validation, pagination.
- End-to-end HTTP tests with real ed25519 signatures (M1 pattern): owner creates
  collection → uploads photo + rendition → creates share → guest opens grid/detail →
  guest comments (allowed tier) / rejected (read tier) → expired share → 410 →
  revoked share → 404.
- Accessibility checklist task (manual) before archiving the change.

## Implementation notes (apply phase)

Refinements recorded during implementation; the sections above remain the
design of record.

- **Slice 1 (schema + storage).** The `RenditionStore` trait and
  `FilesystemStore` live in the new `lumenark-hub-storage` crate; the
  dependency direction extends to `app → api → identity → db → storage →
  core`. The trait is object-safe (boxed futures) so the app holds
  `Arc<dyn RenditionStore>` and tests substitute an in-memory store. The db
  crate gained the sqlx `json` feature for JSONB columns.
- **Slice 2 (owner API).** Rendition `width`/`height` are client-declared
  query parameters (the Hub does not transcode, ADR-010), validated to
  1–10000. Share tokens are 32 random bytes Crockford-encoded (52 chars);
  only the SHA-256 hash is stored. `AppState` carries the rendition store,
  `max_rendition_bytes` (`HUB_MAX_RENDITION_BYTES`, default 10 MiB),
  `max_body_bytes` (rendition limit + 1 MiB slack for the auth middleware's
  body buffering), `gallery_page_size` (`HUB_GALLERY_PAGE_SIZE`, default
  100), and a stricter contribution limiter (default 30/min per IP+token).
  The canonical signing string covers the path **without** the query string
  (axum's `Uri::path()`); query parameters are validated server-side but not
  signed — accepted for M2, revisit in a future algorithm version. Missing
  and foreign resources both return 404 (no existence leak).
  `GET /api/v1/shares` never serializes token hashes or URLs. Test helpers
  moved to `tests/common/mod.rs` (shared across test files).
- **Slice 3 (public gallery).** Template engine: **maud 0.28** (license
  review in `docs/dependencies.md`; askama evaluated as compatible but not
  chosen). maud 0.28 renamed `Markup` to `Html` (the old alias is
  deprecated) — templates use `maud::Html` and `.into_string()` for axum
  responses. The share middleware extracts the token from the request path
  before any await (a `&Request` held across an await is not `Send` because
  axum's `Body` is not `Sync`) and tolerates both the original and the
  nest-stripped URI. Gallery route patterns carry two path parameters
  (`{token}` + one more), so handlers extract `Path<(String, T)>` and
  ignore the token (already resolved). Grid pages use a `JOIN LATERAL`
  query picking the preferred rendition (WebP first); pagination is
  `LIMIT/OFFSET` over `created_at, id`. Rendition ETags are the stored
  SHA-256 in quotes; `If-None-Match` is matched per comma-separated tag.
  `ShareRow` gained `Clone` for request extensions. Accessibility: native
  links only, alt text from title/caption, focus-visible outlines, colors
  verified ≥ WCAG AA (body 16:1, links 7:1, muted 6:1 on white).
- **Slice 4 (guest contributions).** Contribution payloads accept both JSON
  (API clients) and form-encoded bodies (the server-rendered browser forms)
  via a small custom `ContributionPayload<T>` extractor that delegates to
  axum's `Json`/`Form` by Content-Type — no new dependency (axum's `form`
  feature is already enabled by default). Detail pages render tier-gated
  forms that ask for the display name; the server re-validates everything
  (author 1-80 chars, body 1-2000, value 1-5, fixed color palette in
  `core::COLOR_TAG_PALETTE`) and enforces the tier on every request
  (`403 forbidden`). Ratings/color tags upsert per (share, photo, author)
  with `revision + 1` on update (ADR-007 per-author annotations). The
  contribution limiter is keyed by `IP:token` (default 30/min). Audit
  actions: `comment.add` (target = comment id), `rating.set` /
  `color_tag.set` (target = photo id), guest actor = null.
- **Slice 5 (finale).** The complete journey test (`tests/journey.rs`) covers the
  whole vertical slice in one narrative: enroll → collection → photo → rendition →
  share → guest grid/detail → guest comment + rating (form-encoded) → thread
  rendering → audit trail → expiration (410) → fresh share → revocation (404).
  A live smoke test against the real binary (fresh PostgreSQL, filesystem
  storage, CLI-signed requests, guest form post) verified env config, migrations,
  and storage wiring end to end. It also confirmed the per-IP rate limiter
  returns 429 under load and exposed a CLI limitation: `std::env::args()`
  panics on non-UTF-8 arguments, so binary request bodies cannot be signed
  via `--body` — the CLI gained a binary-safe `--body-file <path>` option. The change is archived to
  `openspec/changes/archive/2026-12-27-m2-web-gallery/`; README status and the
  roadmap are updated.
