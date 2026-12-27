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

- [ ] Append-only migration `20261227000105_bearer_api_keys.sql` (design §3:
  `key_hash` column + partial unique index, `public_key` nullable) + sqlx
  queries (`add_device_key` by hash, `find_device_key_by_hash`,
  `DeviceKeyRow` field changes) + integration tests against real PostgreSQL

## Identity crate

- [ ] `check_api_key` (64 hex chars → 32 bytes), `authenticate()` replacing
  `verify_signature()`, enroll/pair/recover registering key hashes with
  algorithm `bearer-v1`; ed25519-dalek removed (design §5)

## HTTP layer

- [ ] Auth middleware: `Authorization: Bearer` parsing + hash verification,
  `Extension(key_id)` unchanged for handlers; `X-Lumenark-*` headers,
  canonical strings, timestamp/nonce tracking deleted (design §6)
- [ ] Request shapes: enroll/pair/recover accept `{"api_key", "label"}`
  (design §7)

## CLI & core

- [ ] CLI `keygen` prints `api_key=<hex>`; `sign` deleted; ed25519-dalek (and
  base64 if unused) removed from the workspace; `core::Algorithm` /
  `canonical_string` deleted (design §8–§9)
- [ ] `docs/dependencies.md` updated (removals recorded)

## Tests & docs

- [ ] Test suite migrated to bearer helpers (`TestClient.api_key`,
  `pair_second_key`, `foreign_client`); `tests/http.rs` auth cases rewritten
  (missing/malformed/unknown/revoked → 401; public routes open)
- [ ] All 74 existing tests green through the migrated helpers
- [ ] `docs/api.md` authentication section + "Trying it locally" rewritten
  (bearer header, curl examples, no signing)
- [ ] Live smoke test re-run with `Authorization: Bearer` curl calls
- [ ] All five checks green; change archived to
  `openspec/changes/archive/<date>-m3-5-bearer-auth/` and roadmap M3.5 row set
  to Done
