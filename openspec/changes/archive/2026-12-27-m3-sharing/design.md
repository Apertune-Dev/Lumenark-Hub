# Design: M3 — Sharing management & contribution lifecycle

Companion to [proposal.md](proposal.md). Implements the remaining Hub-side
requirements of the sharing spec. Builds on M1 (auth, audit) and M2 (shares,
gallery, contributions).

## 1. Goals and non-goals

**Goals:** owners can manage shares after creation and moderate guest
contributions; guests can edit/delete their own contributions within their
browser session; removed photos disappear from live shares. Everything stays
server-enforced and audit-logged.

**Non-goals:** desktop Share dialog, catalog feedback sync, passwords,
never-expires, downloads/watermarking, notifications, gallery display of
ratings/color tags, hard deletes.

## 2. Share management

- `PATCH /api/v1/shares/{id}` (signed, owner): body `{"tier": "...", "expires_at": "..."}`
  — either field optional, at least one required. Tier validated against the
  enum; `expires_at` must be in the future (shortening allowed; past dates
  rejected — revoke covers instant cutoff). Changes take effect on the next
  request (share resolution reads the row every time). Audit: `share.update`.
- `GET /api/v1/shares` extended: each share now includes `contribution_counts`
  `{"comments": n, "ratings": n, "color_tags": n}` (visible, non-hidden
  contributions). New db query with filtered counts (subselects per kind).
- Revocation (M2) unchanged.

## 3. Guest session credential (in-session edit/delete)

The spec requires guests to edit/delete their own contributions "during their
browser session". Design:

- **Issuance:** on a guest's first contribution in a share, the Hub creates a
  `guest_sessions` row (share_id + author_name, 256-bit random secret, only its
  SHA-256 stored) and sets a **session cookie** `lumenark_guest=<secret>` with
  `HttpOnly; SameSite=Lax; Path=/s/{token}` and **no Expires attribute** — the
  browser clears it when the browser closes, matching "during their browser
  session". The server-side row expires with the share.
- **Name claiming:** the first guest to use a display name in a share claims it.
  Later contributions under that name require the matching session cookie
  (403 `author_claimed` otherwise) — prevents impersonating another guest's
  annotations. A guest without a cookie contributing under an unclaimed name
  gets a session for that name.
- **Verification:** edit/delete endpoints read the cookie, hash the secret, and
  look up the session; the contribution's author_name must match the session's
  author_name within the same share. Expired share → the share middleware
  already denies everything.
- **Cookie flags:** `HttpOnly` (no JS access), `SameSite=Lax` (cross-site POSTs
  don't carry it), `Secure` added when the deployment is TLS-terminated (M6 docs
  note; localhost dev exempt). The share token in the URL remains the primary
  credential; the cookie only gates edit/delete of one's own contributions.

## 4. Contribution lifecycle endpoints

Guest routes (behind share resolution + contribution rate limiting):

- `POST /s/{token}/photos/{photo_id}/comments/{comment_id}/edit` — form field
  `body`; verifies session ownership; updates body, `revision + 1`, keeps
  original author and `created_at` (spec). Not allowed on tombstoned comments.
- `POST /s/{token}/photos/{photo_id}/comments/{comment_id}/delete` — sets
  `tombstone = true` (reversible by the owner via moderation).
- Ratings/color tags: editing = re-POSTing to the existing create endpoints
  with the session cookie (upsert already increments revision); ownership is
  enforced by the session check above. Delete = `POST .../ratings/{id}/delete`
  and `.../color-tags/{id}/delete` setting the new `hidden` flag.
- **Response shape:** form-encoded requests get `303 See Other` back to the
  detail page (no-JS browser flow); JSON requests keep JSON responses.

Owner routes (signed):

- `GET /api/v1/shares/{id}/contributions` — lists comments (including hidden),
  ratings, and color tags of the share with author, timestamps, revisions, and
  hidden/tombstone flags. Ownership check via the share's collection.
- `PATCH /api/v1/contributions/{kind}/{id}` — body `{"hidden": true|false}`,
  `kind` ∈ `comments|ratings|color_tags`. Comments map to the existing
  `tombstone` column; ratings/color tags use the new `hidden` column. Audit:
  `comment.hide`/`comment.unhide`, `rating.hide`/…, `color_tag.hide`/… with
  target = contribution id.

Tombstones (not hard deletes) everywhere: recoverable, audit-friendly, and
propagatable by the M4 sync engine (spec: "Deletions SHALL be tombstones that
propagate to all synced clients").

## 5. Photo removal (live share content)

- `DELETE /api/v1/photos/{id}` (signed, owner): sets `removed_at = now()`
  (idempotent soft remove). Audit: `photo.remove`.
- Gallery queries filter `removed_at IS NULL` (grid count/page); detail,
  rendition serving, and contribution endpoints 404 on removed photos.
- Rendition rows and files remain (M4 tombstone propagation, M6 ops cleanup).

## 6. Migration `20261227000104_m3_lifecycle.sql` (append-only)

```sql
ALTER TABLE photos ADD COLUMN removed_at TIMESTAMPTZ;

ALTER TABLE ratings ADD COLUMN id UUID NOT NULL DEFAULT gen_random_uuid();
ALTER TABLE ratings ADD COLUMN hidden BOOLEAN NOT NULL DEFAULT false;
CREATE UNIQUE INDEX ratings_id_key ON ratings (id);

ALTER TABLE color_tags ADD COLUMN id UUID NOT NULL DEFAULT gen_random_uuid();
ALTER TABLE color_tags ADD COLUMN hidden BOOLEAN NOT NULL DEFAULT false;
CREATE UNIQUE INDEX color_tags_id_key ON color_tags (id);

CREATE TABLE guest_sessions (
    id UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    share_id UUID NOT NULL REFERENCES shares (id),
    author_name TEXT NOT NULL,
    secret_hash BYTEA NOT NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    expires_at TIMESTAMPTZ NOT NULL,
    UNIQUE (share_id, author_name)
);
```

## 7. Security notes

- Guest session secrets: 256-bit random, SHA-256 hashed at rest, HttpOnly
  SameSite=Lax session cookie; `Secure` under TLS deployments (M6).
- Name claiming prevents impersonation of another guest's annotations within a
  share; the share link remains the primary credential.
- Moderation and share management are signed owner endpoints with ownership
  checks (404 for foreign resources, no existence leak) and audit entries.
- Hidden/tombstoned contributions are excluded from gallery rendering but
  retained for the owner and for M4 sync.

## 8. Spec delta

Sharing spec, Expiration requirement: the OQ-5 parenthetical is replaced with
the recorded decision (mandatory expiration). No other spec text changes.

## 9. Testing strategy

- db: migration + new/updated queries against real PostgreSQL (counts, session
  lookup, moderation updates, removed-photo filtering).
- HTTP end-to-end (real signatures + cookies): share PATCH (tier change enforced
  on next request, expiration extension restores access), contribution counts,
  guest session issuance on first contribution, name-claim 403, guest edit
  (revision increment, author preserved), guest delete (tombstone disappears
  from thread), owner moderation list + hide/unhide, photo removal (grid/detail/
  rendition 404), form-post 303 redirects.
- Journey test extended or a new M3 journey covering the full lifecycle.

## 10. Dependencies

None new. Cookie handling uses axum/http primitives; hashing reuses
`core::sha256_bytes`; randomness reuses `rand`.

## Implementation notes (apply phase)

Refinements recorded during implementation; the sections above remain the
design of record.

- **Slice 1 (schema + db).** Migration `20261227000104_m3_lifecycle.sql` as
  designed, plus a lookup index on `guest_sessions (share_id, secret_hash)`
  for cookie verification. `PhotoRow` gained `removed_at` (find/list SELECTs
  updated); gallery filtering arrives with the photo-removal slice.
  Upsert responses (`RatingRow`/`ColorTagRow`) are unchanged; moderation uses
  the new `RatingEntryRow`/`ColorTagEntryRow`. `update_share` uses COALESCE so
  unset fields keep their values. Postgres `timestamptz` truncates to
  microseconds — tests compare at that precision.
- **Slice 2 (share management).** `PATCH /api/v1/shares/{id}` implemented with
  future-only expiration validation and `share.update` audit entries; the
  MethodRouter `.patch()` method needs no extra import. `GET /api/v1/shares`
  now embeds `contribution_counts` (visible only) — `ContributionCounts`
  gained `serde::Serialize` so the API embeds the db type directly. Counts are
  computed per share in the handler (owner-scale N+1, acceptable). Four new
  end-to-end tests: tier change enforced on the next request (both
  directions), expiration extension restoring access after 410, patch
  validation + unknown share 404, visible-only counts + audit.
- **Slice 3 (guest sessions & lifecycle).** Session cookie
  `lumenark_guest=<hex>` (HttpOnly; SameSite=Lax; Path=/s/{token}; no Expires —
  browser-session lifetime). The stored hash is SHA-256 of the hex encoding —
  the exact string the browser returns — so issuance and verification hash
  identical bytes. Name claiming: the first contribution without a cookie
  claims the display name per share; later use without the matching cookie →
  403 `author_claimed`, cookie/name mismatch → 403 `author_mismatch`, unknown
  cookie → 403 `invalid_session`, edit/delete without a cookie → 403
  `session_required`. Enforcement follows the share's *current* expiration
  (the share middleware runs before any session check), so a PATCH extension
  revives existing sessions — covered by a test. Comment edit guards
  `NOT tombstone` in the UPDATE, so editing a tombstoned comment 404s;
  comment delete sets the tombstone flag, rating/color-tag delete sets the
  new `hidden` flag. Re-POSTing a rating/color tag after a delete does **not**
  revive the hidden row (the upsert leaves `hidden` untouched) — only the
  owner can unhide via slice-4 moderation; flagged for owner review.
  All lifecycle routes are POST (`.../edit`, `.../delete`) because no-JS HTML
  forms cannot issue PATCH/DELETE. Form-encoded contribution responses →
  `303 See Other` with `Location` back to the detail page; JSON clients keep
  JSON. The detail page renders edit/delete forms only on the session
  author's own comments. Eight new end-to-end tests in
  `tests/guest_lifecycle.rs`; the existing contribution, journey, and
  share-management tests now thread session cookies (name claiming) and
  expect 303 for form posts.
- **Owner decision 2026-12-27 (ADR-011).** The M4 machine-to-machine propagation
  semantics for photo deletion were refined: deletion notices clean up local edits
  without deleting remote files, collaboration files live in TTL caches (default 1
  day) with on-demand re-fetch via Hub store-and-forward. Slice 4's Hub-side photo
  removal from live shares (this change §5) is unaffected — it manages the share
  gallery view, not the machine-to-machine file lifecycle; the "M4 tombstone
  propagation" parenthetical in §5 refers to change records, whose client-side
  effect is now specified in the collaboration spec.
- **Slice 4 (owner moderation & photo removal).** `GET /api/v1/shares/{id}/contributions`
  returns the share's comments (incl. tombstoned), ratings, and color tags
  (incl. hidden) with author, timestamps, revisions, and flags; the db row
  types gained `serde::Serialize` (same pattern as `ContributionCounts` in
  slice 2). `PATCH /api/v1/contributions/{kind}/{id}` with `{"hidden": bool}`
  maps comments to the tombstone column and ratings/color tags to the hidden
  column; ownership is verified via the contribution's share → collection
  **before** any mutation, so foreign and missing contributions are
  indistinguishable (404). Audit actions are `comment.hide`/`comment.unhide`,
  `rating.hide`/…, `color_tag.hide`/… with the contribution id as target.
  `DELETE /api/v1/photos/{id}` sets `removed_at` (idempotent — a second
  delete is 204 without a duplicate audit entry, matching `revoke_share`);
  rendition rows and files remain. Gallery filtering: `count_gallery_photos`
  and `list_gallery_page` gained `removed_at IS NULL`; the detail handler,
  rendition serving, and `ensure_photo_in_share` (which gates every
  contribution endpoint) 404 on removed photos. Contributions on removed
  photos stay listed in the moderation list and in contribution counts —
  removal hides the photo, not its history. Three new end-to-end tests in
  `tests/moderation.rs`; `tests/common/mod.rs` gained a `foreign_client`
  helper (second user inserted via SQL, since enroll is first-owner-only)
  for foreign-ownership 404 assertions.
- **Slice 5 (finale).** `tests/journey.rs` gained `m3_sharing_lifecycle_journey`:
  the whole M3 narrative in one test — share creation, guest session issuance
  on first contribution, name-claim 403, form-post 303, guest comment edit
  (revision 2) and rating delete, tier lowering enforced on the next request,
  moderation list + hide/unhide round-trip, expiration cutting access (410)
  and the owner's extension reviving the same session, photo removal emptying
  the grid, and the audit trail containing every M3 action. The live smoke
  test against the real binary (fresh PostgreSQL, filesystem storage,
  CLI-signed owner requests, guest cookie flow captured from Set-Cookie
  headers) passed end to end: cookie flags (HttpOnly, SameSite=Lax), name
  claiming, edit/delete ownership, tier enforcement, moderation hide/unhide,
  photo-removal 404s with the rendition row preserved, and the complete audit
  trail. The change is archived to
  `openspec/changes/archive/2026-12-27-m3-sharing/`; the roadmap M3 row is set
  to Done and the README status updated.
