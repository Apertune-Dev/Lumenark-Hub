# Proposal: M3.5 — Bearer API key authentication

- **Status:** Proposed (awaiting owner review)
- **Date:** 2026-12-27
- **Specs implemented:** `identity` (Request Authentication, API Key Generation,
  Owner Enrollment — as updated by ADR-012) — **no spec deltas**: the identity
  spec already describes the bearer model (PR #26); this change implements it
- **Design:** [design.md](design.md) · **Tasks:** [tasks.md](tasks.md)
- **Depends on:** PR #26 (ADR-012 requirements update) merging first

## Summary

Replace the shipped ed25519-v1 request-signing authentication with the
owner-decided bearer API key model ([ADR-012](../../../docs/decisions/012-bearer-api-key-authentication.md)):
the Lumenark client generates a random API key, presents it as an
`Authorization: Bearer <key>` header on every authenticated request, and the Hub
verifies it by SHA-256 hash lookup, storing only the hash. TLS remains mandatory
for non-localhost connections (platform spec), which is what makes a bearer
credential safe in transit.

M1–M3 shipped and tested with request signing; this change reworks that
mechanism everywhere it appears: auth middleware, enrollment/pairing/recovery
request shapes, key storage, the dev CLI, the test suite, and `docs/api.md`.

## Why this increment now

ADR-012 (owner decision, 2026-12-27) superseded ADR-005's signing mechanism.
M4 (collaboration & sync) builds directly on app↔Hub authentication, so the
auth foundation should be settled before M4 design starts. The rework is
mechanical — no behavior changes beyond the credential format — and the test
suite (74 tests) gives a tight safety net.

## Scope

**In:**

- Append-only migration: `device_keys.key_hash` (unique where present),
  `public_key` becomes nullable ([design §3](design.md))
- db layer: hash-based key lookup, key registration by hash ([design §4](design.md))
- identity crate: enroll/pair/recover register client-generated keys;
  `authenticate()` replaces `verify_signature()` ([design §5](design.md))
- auth middleware: `Authorization: Bearer <key>` parsing + hash verification
  ([design §6](design.md))
- API request shapes: `{"api_key", "label"}` for enroll/pair/recover
  ([design §7](design.md))
- dev CLI: `keygen` generates an API key; `sign` removed ([design §8](design.md))
- core cleanup: `Algorithm`/`canonical_string` removed; ed25519-dalek and
  (if unused) base64 dependencies dropped ([design §9](design.md))
- test suite migration + `docs/api.md` auth section rewrite + smoke script
  update ([design §10](design.md)–[§11](design.md))

**Out:** TLS termination itself (platform spec, M6 reverse-proxy guides),
guest gallery auth (link tokens, unchanged), key rotation endpoints (pair new +
revoke old covers it), changes to pairing-code/recovery-code mechanics, rate
limiting, audit model, any M4 collaboration scope.

## Spec deltas

None. PR #26 already updated the identity spec to the bearer model (API Key
Generation, Owner Enrollment, Request Authentication, Key Revocation) and
requirements.md (ID-01/02/04, SEC-01/02). This change implements those
requirements as written; any deviation found during apply is recorded in the
design's implementation notes and flagged in the apply PRs.

## Open points for the reviewer

1. **Key format.** Proposal: 32 random bytes rendered as 64 lowercase hex
   characters (reuses `core::to_hex`; spec minimum is 128 bits entropy).
   Alternative: base64url (shorter, 43 chars). Confirm or adjust.
2. **Existing keys.** Keys registered under ed25519-v1 signing cannot be
   converted (the plaintext secret never existed server-side — only public
   keys were stored). Proposal: they simply stop authenticating (their
   `key_hash` is NULL); the owner re-enrolls via the recovery code flow or
   pairs a new device. Acceptable for a pre-1.0 self-hosted project? Confirm.
3. **Algorithm label.** Proposal: new keys are registered with
   `algorithm = 'bearer-v1'` in the existing `algorithm` column (old rows keep
   `'ed25519-v1'`, documenting which mechanism each key used). Confirm.
4. **Header parsing.** Proposal: accept the `Bearer` scheme
   case-insensitively per RFC 7235; exactly one credential; malformed or
   missing → `401 unauthorized`. Confirm.
5. **CLI simplification.** Proposal: `lumenark-hub-cli sign` is deleted
   (nothing to sign anymore); `keygen` prints `api_key=<hex>`. The smoke
   script and docs switch to plain `curl -H "Authorization: Bearer ..."`.
   Confirm no other consumer of `sign` exists (the Lumenark app integration
   is not yet written).
