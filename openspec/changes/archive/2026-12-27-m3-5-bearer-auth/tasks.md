# Tasks: M3.5 — Bearer API key authentication

Ordered checklist. Rules from AGENTS.md apply: no task is checked off before its
verification passes; migrations are append-only; all five checks (`fmt`,
`clippy -D warnings`, `cargo test` with `DATABASE_URL`, `check_docs.py`, python
unittests) must be green before each PR.

## Decisions (recorded with this proposal)

- [ ] Owner confirms scope and open points 1–5 (key format, existing-keys
  re-enrollment, algorithm label, header parsing, CLI `sign` removal);
  ADR-012 (PR #26) merged first

## Data model

- [x] Append-only migration `20261227000105_bearer_api_keys.sql` (design §3:
  `key_hash` column + partial unique index, `public_key` nullable) + additive
  sqlx queries (`add_device_key_with_hash`, `find_device_key_by_hash` returning
  a new `DeviceKeyAuthRow`) + integration tests against real PostgreSQL.
  NOTE (apply replan 2026-12-27): `DeviceKeyRow` field changes moved to the
  auth-switch slice — changing `public_key` to `Option` breaks compilation of
  the middleware and identity crate, so it lands with the switch.

## Identity crate

- [x] `check_api_key` (64 hex chars → 32 bytes), `authenticate()` replacing
  `verify_signature()`, enroll/pair/recover registering key hashes with
  algorithm `bearer-v1`; ed25519-dalek import removed (design §5). Landed in
  the auth-switch slice together with the HTTP layer (see note below).

## HTTP layer

- [x] Auth middleware: `Authorization: Bearer` parsing + hash verification,
  `Extension(key_id)` unchanged for handlers; `X-Lumenark-*` headers,
  canonical strings, timestamp/nonce tracking deleted (design §6)
- [x] Request shapes: enroll/pair/recover accept `{"api_key", "label"}`
  (design §7)

## Apply replan (2026-12-27): the auth switch is atomic

The middleware, identity crate, request shapes, `DeviceKeyRow` field changes,
and the test-suite helper migration cannot be separated into independently
green PRs: switching the middleware to bearer-only breaks every signed-request
test, and changing `DeviceKeyRow.public_key` to `Option` breaks compilation of
the middleware and identity crate. The apply therefore runs as four slices:

1. **Schema** (`feat/m35-schema`): migration + additive db layer + db tests
   (above; no behavior change).
2. **Auth switch** (`feat/m35-auth`): `DeviceKeyRow` fields + identity crate +
   middleware + request shapes + test-helper migration (`TestClient.api_key`,
   `authed`/`authed_raw`) + `tests/http.rs` auth cases + full suite green.
3. **CLI & core** (`feat/m35-cli-core`): CLI `keygen`/`sign`, core
   `Algorithm`/`canonical_string`, workspace dependency removal,
   `docs/dependencies.md`.
4. **Finale** (`feat/m35-finale`): `docs/api.md` rewrite, live smoke test with
   Bearer curl calls, archive, roadmap M3.5 row → Done.

## CLI & core

- [x] CLI `keygen` prints `api_key=<hex>`; `sign` deleted; ed25519-dalek and
  base64 removed from the workspace; `core::Algorithm` / `canonical_string`
  (and `body_hash_hex`) deleted (design §8–§9) — slice 3
- [x] `docs/dependencies.md` updated (removals recorded in a new "Removed"
  section) — slice 3

## Tests & docs

- [x] Test suite migrated to bearer helpers (`TestClient.api_key`,
  `pair_second_key`, `foreign_client`); `tests/http.rs` auth cases rewritten
  (missing/malformed/unknown/revoked → 401; public routes open) — slice 2
- [x] All 74 existing tests green through the migrated helpers — slice 2
- [x] `docs/api.md` authentication section + "Trying it locally" rewritten
  (bearer header, curl examples, no signing) — slice 4
- [x] Live smoke test re-run with `Authorization: Bearer` curl calls — slice 4
  (passed end to end against the real binary)
- [x] All five checks green; change archived to
  `openspec/changes/archive/2026-12-27-m3-5-bearer-auth/` and roadmap M3.5 row
  set to Done — slice 4
