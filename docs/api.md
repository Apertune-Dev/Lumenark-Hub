# Lumenark Hub API (M1)

Base URL: `http://127.0.0.1:8080/api/v1` (default bind; override with
`HUB_BIND_ADDR`). Bodies are JSON. Errors follow
`{"error": {"code": "...", "message": "..."}}` with a stable machine-readable
`code`. Internal errors are logged server-side with their cause.

## Authentication (ed25519-v1)

Authenticated endpoints require five headers, signed per design §4:

| Header | Meaning |
|---|---|
| `X-Lumenark-Key-Id` | UUID of the `device_keys` row |
| `X-Lumenark-Timestamp` | Unix seconds; must be within ±300 s of server time |
| `X-Lumenark-Nonce` | Random value, unique per key (replay protection) |
| `X-Lumenark-Alg` | `ed25519-v1` (the only supported algorithm) |
| `X-Lumenark-Signature` | Base64 ed25519 signature over the canonical string |

Canonical string (UTF-8, `\n`-separated, six lines):

```text
ed25519-v1
<METHOD>
<PATH>
<TIMESTAMP>
<NONCE>
<SHA256-HEX of the raw request body>
```

`PATH` is the original request path including the `/api/v1` prefix (before
router nesting strips it). The private key never leaves the client; the Hub
stores public keys only. Revoked keys and replayed nonces are rejected with
`401`.

## Endpoints

| Method & path | Auth | Purpose |
|---|---|---|
| `POST /enroll` | none (first run only) | Create the owner; returns a one-time recovery code + lockout warning |
| `POST /pairing-codes` | signed | Create a single-use pairing code (10 min expiry, max 5 attempts) |
| `POST /pair` | none (redeems code) | Register an additional device key for the same user |
| `GET /keys` | signed | List the user's device keys |
| `DELETE /keys/{id}` | signed | Revoke a key, effective immediately |
| `POST /recover` | none (redeems recovery code) | Revoke all keys, register a new owner key |
| `GET /audit` | signed | List the 100 most recent audit entries |
| `GET /health` | none | Liveness probe (`ok`) |

Request bodies: `enroll`/`pair`/`recover` take `{"public_key": "<64 hex
chars>", "label": "..."}`; `pair`/`recover` also take `"code"`. Pairing codes
are 20 Crockford-base32 characters, recovery codes 26; only their SHA-256
hashes are stored.

Rate limit: 10 requests/minute per client IP on all routes (override with
`HUB_RATE_LIMIT_PER_MIN`); exceeded requests get `429 rate_limited`.

## Trying it locally (dev)

```bash
# Dev database and server (see AGENTS.md for details):
podman run -d --name lumenark-hub-pg -e POSTGRES_USER=hub -e POSTGRES_PASSWORD=hub \
  -e POSTGRES_DB=lumenark_hub -p 55432:5432 docker.io/library/postgres:18-alpine
HUB_DATABASE_URL=postgres://hub:hub@localhost:55432/lumenark_hub \
  cargo run -p lumenark-hub-app

# Generate a dev keypair (never for production):
cargo run -p lumenark-hub-cli -- keygen

# Enroll (public, first run only) — save the recovery_code from the response!
curl -s -X POST http://127.0.0.1:8080/api/v1/enroll \
  -H 'content-type: application/json' \
  -d '{"public_key":"<public_key_hex>","label":"my-laptop"}'

# Sign a request and call an authenticated endpoint — pass the printed
# x-lumenark-* lines as curl -H headers:
cargo run -p lumenark-hub-cli -- sign --key <secret_key_hex> --key-id <key_id> \
  --method GET --path /api/v1/keys
curl -s http://127.0.0.1:8080/api/v1/keys \
  -H 'x-lumenark-key-id: <key_id>' -H 'x-lumenark-timestamp: <ts>' \
  -H 'x-lumenark-nonce: <nonce>' -H 'x-lumenark-alg: ed25519-v1' \
  -H 'x-lumenark-signature: <base64>'
```

## M2 owner endpoints (collections, photos, renditions, shares)

All signed (ed25519-v1) like the M1 endpoints above. **Sign the path without
the query string** — the canonical string covers method + path + timestamp +
nonce + body hash; query parameters are validated server-side but not signed
(a known property, see the M2 design implementation notes).

| Method & path | Purpose |
|---|---|
| `POST /api/v1/collections` | Create a collection `{"name": "..."}` → 201 |
| `POST /api/v1/collections/{id}/photos` | Add photo metadata `{"title","caption","capture_time","metadata"}` → 201 |
| `PUT /api/v1/photos/{id}/rendition?format=webp&width=2048&height=1365` | Upload rendition bytes (raw body) → rendition JSON |
| `POST /api/v1/shares` | Create a share `{"collection_id","tier","expires_at","allow_location","metadata_visibility"}` → 201 with `url` (token shown once) |
| `GET /api/v1/shares` | List own shares with visible `contribution_counts` (never includes tokens or token hashes) |
| `PATCH /api/v1/shares/{id}` | Change tier and/or extend expiration `{"tier","expires_at"}` (M3; future-only, unset fields keep values) → updated share |
| `DELETE /api/v1/shares/{id}` | Revoke a share (idempotent) → 204 |
| `GET /api/v1/shares/{id}/contributions` | Moderation list: all comments (incl. tombstoned), ratings, and color tags (incl. hidden) of the share with author, timestamps, revisions, and flags (M3) |
| `PATCH /api/v1/contributions/{kind}/{id}` | Hide/unhide one contribution `{"hidden": bool}`, `kind` ∈ `comments\|ratings\|color_tags` (M3; comments map to the tombstone column) → `{"id","kind","hidden"}` |
| `DELETE /api/v1/photos/{id}` | Soft-remove a photo (M3; idempotent) → 204; the gallery then 404s it everywhere |

Rendition uploads carry raw image bytes as the request body; sign them with
`lumenark-hub-cli sign --body-file <path>` (binary-safe — `--body` cannot carry
non-UTF-8 bytes through argv). `format` must be
`jpeg` or `webp` and must match the sniffed magic bytes; the size limit is
`HUB_MAX_RENDITION_BYTES` (default 10 MiB, exceeded → `413 too_large`).
`width`/`height` are client-declared (the Lumenark app renders renditions;
the Hub does not transcode — ADR-010). Missing and foreign resources both
return `404 not_found` (no existence leak).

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
contribution endpoints then answer `404` for it, while rendition rows and
files remain on the Hub (cleanup arrives with M4/M6) and its contributions
remain visible in the moderation list. `photo.remove` is audit-logged once
per photo (repeat deletes are idempotent `204`s).

## Public gallery (`/s/{token}`)

No signatures — the link token is the only credential. All gallery routes
run behind share resolution: unknown or revoked tokens get `404 not_found`
(no existence leak), expired shares get `410 share_expired`.

| Method & path | Purpose |
|---|---|
| `GET /s/{token}` | Grid view (HTML): photos with renditions, paginated (`?page=`, `HUB_GALLERY_PAGE_SIZE` default 100), lazy-loaded images |
| `GET /s/{token}/photos/{photo_id}` | Detail view (HTML): rendition, visible metadata, comment thread oldest first |
| `GET /s/{token}/renditions/{photo_id}.{format}` | Rendition bytes (`image/jpeg` / `image/webp`) with `Cache-Control: public, max-age=31536000, immutable` and `ETag` (SHA-256); `If-None-Match` returns `304` |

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
