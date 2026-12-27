# Design: M3.5 — Bearer API key authentication

Companion to [proposal.md](proposal.md). Implements the identity spec as updated
by ADR-012 (PR #26): client-generated bearer API keys replace ed25519-v1 request
signing. Builds on M1 (identity, audit) — no M2/M3 behavior changes.

## 1. Goals and non-goals

**Goals:** authenticated requests carry `Authorization: Bearer <key>`; the Hub
verifies by SHA-256 hash lookup and stores only hashes; enrollment/pairing/
recovery register client-generated keys; the signing machinery (canonical
strings, `X-Lumenark-*` headers, ed25519) is fully removed; all 74 existing
tests keep passing with migrated helpers.

**Non-goals:** TLS termination (M6), guest gallery auth, key rotation
endpoints, pairing/recovery code mechanics, rate limiting, audit model, M4
scope.

## 2. Key format & credential lifecycle

- **Generation (client-side):** 32 secure random bytes → 64 lowercase hex
  characters (`core::to_hex`). Spec minimum is 128 bits of entropy; the
  implementation generates 256 bits. Stored in the Lumenark app's local secure
  storage; the Hub never sees the plaintext except in transit at registration
  and on each authenticated request.
- **Registration:** enroll / pair / recover transmit the client-generated key
  in the request body (JSON `api_key` field); the Hub stores
  `SHA-256(key bytes)` only. Remote connections must be TLS-secured (platform
  spec) — localhost development excepted.
- **Presentation:** `Authorization: Bearer <64 hex chars>` on every
  authenticated request. Scheme matched case-insensitively (RFC 7235).
- **Verification:** hash the presented key, look up `device_keys.key_hash`,
  reject if missing or `revoked_at` is set. Lookup by hash index — no secret
  comparison in application code (same pattern as share tokens).
- **Revocation / recovery:** unchanged mechanics — revoke by key id (owner
  API), recovery code registers a new client-generated key and revokes all
  previous ones.

## 3. Migration `20261227000105_bearer_api_keys.sql` (append-only)

```sql
ALTER TABLE device_keys ALTER COLUMN public_key DROP NOT NULL;
ALTER TABLE device_keys ADD COLUMN key_hash BYTEA;
CREATE UNIQUE INDEX device_keys_key_hash ON device_keys (key_hash)
    WHERE key_hash IS NOT NULL;
```

- Existing rows keep their `public_key` and get `key_hash = NULL` — they can
  no longer authenticate (open point 2 in the proposal: re-enroll via recovery).
- New rows: `public_key = NULL`, `key_hash` set, `algorithm = 'bearer-v1'`
  (old rows keep `'ed25519-v1'` — the column documents each key's mechanism).
- No columns are dropped (append-only rule); `public_key` cleanup can happen in
  a later change once no ed25519 keys remain.

## 4. db layer (`lumenark-hub-db`)

- `DeviceKeyRow`: `public_key` becomes `Option<Vec<u8>>`, new field
  `key_hash: Option<Vec<u8>>`.
- `add_device_key(conn, user_id, key_hash, label, algorithm)` — registers by
  hash (replaces the public-key parameter; all three call sites in identity
  move over together).
- New `find_device_key_by_hash(conn, hash) -> Option<DeviceKeyRow>`.
- `find_device_key`, `list_device_keys`, `revoke_device_key`,
  `revoke_all_keys_of_user`, `count_users`, `create_user` unchanged.
- db tests: registration by hash, lookup by hash, unique-hash constraint,
  revoked-key lookup still returns the row (revocation checked by caller).

## 5. identity crate (`lumenark-hub-identity`)

- New `check_api_key(key: &str) -> Result<[u8; 32], IdentityError>`: exactly 64
  hex chars, decoded to 32 bytes; error `InvalidApiKey` replaces
  `InvalidPublicKey`/`InvalidSignature`.
- `enroll(conn, api_key, label)`, `redeem_pairing_code(conn, code, api_key,
  label)`, `recover(conn, code, api_key, label)`: hash the key
  (`sha256_bytes`) and register via the new `add_device_key`; algorithm
  `'bearer-v1'`. Transaction structure, pairing-code claiming, attempt limits,
  recovery-code single-use, and audit actions unchanged.
- New `authenticate(conn, api_key) -> Result<DeviceKeyRow, IdentityError>`:
  validate format → hash → `find_device_key_by_hash` → `KeyNotFound` if
  absent → `KeyRevoked` if revoked. Replaces `verify_signature` (deleted) and
  is what the auth middleware calls.
- `require_active_key(conn, key_id)` unchanged (owner-API guards keep working
  on the key id the middleware attaches).
- `ed25519-dalek` import and dependency removed.

## 6. auth middleware (`lumenark-hub-api/src/auth.rs`)

- `authenticate()` rewritten: read the `Authorization` header → strip the
  `Bearer ` scheme (case-insensitive) → `identity::authenticate` → attach
  `Extension(key_id)` exactly as today, so no handler changes.
- Missing header, malformed scheme, invalid key format, unknown hash, revoked
  key → `401 unauthorized` (error codes: `missing_credentials`,
  `invalid_credentials` — final codes confirmed during apply).
- The five `X-Lumenark-*` headers, canonical-string construction, timestamp
  window, and nonce replay tracking are deleted. Rate-limit layer order
  (rate limit before auth) unchanged.
- Bearer keys need no nonce/timestamp: the credential *is* the key, and
  interception is prevented by TLS (platform spec) rather than by
  request-level freshness.

## 7. API request/response shapes (`routes.rs`)

| Endpoint | Before (M1) | After (M3.5) |
|---|---|---|
| `POST /api/v1/enroll` | `{"public_key": hex, "label"}` | `{"api_key": "<64 hex>", "label"}` |
| `POST /api/v1/pair` | `{"code", "public_key", "label"}` | `{"code", "api_key", "label"}` |
| `POST /api/v1/recover` | `{"code", "public_key", "label"}` | `{"code", "api_key", "label"}` |
| authenticated requests | 5 `X-Lumenark-*` headers | `Authorization: Bearer <key>` |

Responses unchanged: enroll still returns `key_id` + one-time `recovery_code`;
`GET /api/v1/keys` still lists id/label/algorithm/created_at/revoked (algorithm
now reads `bearer-v1` for new keys). Public routes (enroll, pair, recover,
health) and the guest gallery are untouched.

## 8. dev CLI (`lumenark-hub-cli`)

- `keygen`: prints `api_key=<64 hex>` (32 random bytes) — this is now the only
  credential the CLI produces.
- `sign`: **deleted** — no canonical strings exist anymore. The smoke script
  and `docs/api.md` examples switch to plain
  `curl -H "Authorization: Bearer $API_KEY"`.
- `ed25519-dalek` and `base64` dependencies removed from the CLI crate (if
  base64 has no remaining user in the api crate either, it leaves the
  workspace too — confirmed during apply).

## 9. core cleanup & dependencies

- `core::Algorithm` enum and `core::canonical_string` deleted (only the auth
  path used them); their unit tests deleted with them.
- Workspace dependencies removed: `ed25519-dalek` (identity, cli, api
  dev-deps). `base64` removed if unused after the rework (api used it for
  signature encoding). No new dependencies — hashing reuses `core::sha256_bytes`
  (sha2), randomness reuses `rand`.
- `docs/dependencies.md` updated: ed25519-dalek (and base64 if dropped) marked
  removed with the reason.

## 10. Security notes

- **TLS is the load-bearing control.** A bearer key is replayable by anyone
  who intercepts it; the platform spec's TLS requirement for non-localhost
  connections is what makes the model safe. Localhost plaintext is accepted for
  development only.
- **Hash-only storage** limits the damage of a database leak to offline
  brute-force against 256-bit keys (infeasible).
- **No header logging:** the Hub must never log `Authorization` headers;
  verify during apply that error paths (`eprintln!` diagnostics) don't echo
  request headers.
- **Rate limiting** on auth failures unchanged (existing middleware).
- **Hash lookup timing** leaks only hash existence, identical to the share
  token pattern already shipped.

## 11. Testing strategy

- **db:** migration + new queries against real PostgreSQL (slice 1).
- **identity:** enroll/pair/recover with API keys, authenticate
  valid/unknown/revoked/malformed (slice 2).
- **HTTP end-to-end:** the full existing suite (74 tests) migrated to bearer
  helpers — `TestClient` holds an `api_key` string instead of a `SigningKey`;
  `signed()`/`signed_raw()` become plain header injection; `pair_second_key`
  and `foreign_client` generate/insert key hashes. `tests/http.rs` auth cases
  rewritten: missing header → 401, malformed key → 401, unknown key → 401,
  revoked key → 401, public routes still open.
- **Journey + smoke:** the M2/M3 journeys run unchanged through the migrated
  helpers; the live smoke script switches from CLI-signed requests to
  `Authorization: Bearer` curl calls (slice 5).
- **Docs:** `docs/api.md` authentication section rewritten ( bearer header,
  key format, curl examples); "Trying it locally" no longer mentions signing.

## Implementation notes (apply phase)

Refinements recorded during implementation; the sections above remain the
design of record.
- **Slice 2 (auth switch, atomic).** Landed together as planned: `DeviceKeyRow`
  (`public_key` → `Option`, + `key_hash`), identity crate (`check_api_key`,
  `authenticate()` replacing `verify_signature()`, enroll/pair/recover by hash
  with `bearer-v1`), middleware (`Authorization: Bearer`, scheme
  case-insensitive, credential extracted to an owned `String` **before** any
  await — `&Request` is not Send because axum's Body is not Sync), request
  shapes (`{"api_key", "label"}`), `AppState.max_body_bytes` removed (no more
  body buffering for hashing), error mapping (`InvalidApiKey` → 400).
  Test helpers migrated (`TestClient.api_key`, `authed`/`authed_raw` replacing
  `signed`/`signed_raw`, `pair_second_key` returns the api key,
  `foreign_client` inserts `key_hash`); `tests/http.rs` nonce/tamper cases
  replaced by malformed/unknown-key and case-insensitive-scheme cases;
  identity tests use deterministic 64-hex keys + a new `authenticate` test.
  74 tests green (http.rs net −1: nonce/tamper cases removed, scheme case
  added). `base64` dropped from the api crate and `ed25519-dalek` from the
  identity crate already here (both unused after the switch); the CLI and
  workspace-level removals remain for slice 3. The `auth_nonces` table and
  `record_nonce`/`cleanup_expired_nonces` db functions are now unused —
  function removal and table cleanup deferred to slice 3 / M6.
- **Slice 3 (CLI & core cleanup).** CLI rewritten to a single `keygen` command
  printing `api_key=<64 hex>`; `sign` and its option parser deleted. Core:
  `Algorithm`, `canonical_string`, `body_hash_hex` and their three unit tests
  deleted (core tests 14 → 11; workspace total 74 → 71). db: `record_nonce` /
  `cleanup_expired_nonces` removed (unused after the switch); the
  `auth_nonces` table remains — append-only migrations mean it is dropped only
  by a future migration (M6 cleanup candidate). Dependencies: ed25519-dalek
  and base64 removed from the workspace, the CLI crate (also chrono), the api
  dev-dependencies, and the identity crate (latter two in slice 2);
  docs/dependencies.md gained a "Removed" section recording both with reasons.
- **Slice 4 (finale).** `docs/api.md` authentication section rewritten for the
  bearer model (single `Authorization: Bearer` header, 64-hex key format,
  hash-only storage, TLS note); endpoint table auth column, request bodies,
  "Trying it locally" (CLI `keygen` + plain curl), M2 intro, and rendition
  upload notes updated — no signing references remain. The live smoke test
  was converted from CLI-signed requests to `Authorization: Bearer` curl calls
  and passed end to end against the real binary (enroll with `api_key`, owner
  CRUD, rendition upload via `--data-binary`, share, guest cookie flow, tier
  enforcement, moderation, photo removal, audit trail). The change is archived
  to `openspec/changes/archive/2026-12-27-m3-5-bearer-auth/`; the roadmap M3.5
  row is set to Done and the README status updated.
