# Design: M1 — Core server & identity

Companion to [proposal.md](proposal.md). Implements `identity` and `platform` spec
requirements; introduces no spec changes.

## 1. Workspace and crates

Mirror Lumenark's crate-per-subsystem rule (ADR-001 there; our
[ADR-003](../../../docs/decisions/003-rust-backend-with-web-frontend.md)): domain types
without I/O in a core crate, one-way dependency direction.

| Crate | Responsibility |
|---|---|
| `lumenark-hub-core` | Domain types (KeyId, UserId, PairingCode), canonical signing-string construction. No I/O. |
| `lumenark-hub-db` | PostgreSQL pool, append-only migrations, queries (`sqlx`). |
| `lumenark-hub-identity` | Enrollment, pairing, recovery, revocation, signature verification, nonce store. |
| `lumenark-hub-api` | `axum` routers, auth middleware, rate limiting, JSON error format. |
| `lumenark-hub-app` | Binary: configuration, wiring, startup. |
| `lumenark-hub-cli` | Dev tool: local keypair generation and request signing for tests. Never deployed. |

Dependency direction (one way): `app → api → identity → db → core`.

## 2. HTTP framework and API shape

`axum` on `tokio` (matches Lumenark's async runtime, ADR-006 there). All routes under
`/api/v1` so the API is versioned from day one (platform spec, versioned API). JSON
error format everywhere: `{ "error": { "code": "...", "message": "..." } }`.

| Method & path | Auth | Purpose |
|---|---|---|
| `POST /api/v1/enroll` | none — only while no owner exists | Register first owner key; returns one-time recovery code |
| `POST /api/v1/pairing-codes` | any active key of the owner user | Create a single-use pairing code |
| `POST /api/v1/pair` | none — redeems a pairing code | Register an additional device key |
| `GET /api/v1/keys` | any active key | List device keys of the user |
| `DELETE /api/v1/keys/{id}` | any active key of the owner user | Revoke a key, effective immediately |
| `POST /api/v1/recover` | none — redeems a recovery code | Register a new owner key after key loss; revokes old keys |
| `GET /api/v1/audit` | any active key of the owner user | List the audit log |
| `GET /api/v1/health` | none | Liveness probe |

## 3. Database schema (M1 tables)

Migrations via `sqlx::migrate!`, **append-only** — never edit an applied migration
(same rule as Lumenark's catalog).

| Table | Key columns | Notes |
|---|---|---|
| `users` | `id uuid pk`, `created_at` | M1 has exactly one user (the owner). Roles/membership tables arrive with M4. |
| `device_keys` | `id uuid pk`, `user_id fk`, `public_key bytea unique` (32 bytes), `label text`, `algorithm text default 'ed25519-v1'`, `created_at`, `revoked_at null` | Capabilities derive from the user, not the key: every active key of the owner user has owner capabilities (identity spec, pairing scenario). |
| `pairing_codes` | `id uuid pk`, `user_id fk`, `code_hash bytea unique`, `created_at`, `expires_at`, `used_at null`, `attempts int default 0` | Only SHA-256 hashes stored. |
| `recovery_codes` | `id uuid pk`, `user_id fk`, `code_hash bytea unique`, `created_at`, `used_at null` | One active code per user (partial unique index on `user_id where used_at is null`). |
| `auth_nonces` | `key_id fk`, `nonce text`, `expires_at`, `pk (key_id, nonce)` | Replay protection; expired rows removed by a periodic cleanup task. |
| `audit_log` | `id bigserial pk`, `actor_key_id null`, `action text`, `target uuid null`, `created_at`, `details jsonb` | Identity operations write here (platform spec, audit log). |

## 4. Request authentication — signed requests

Algorithm id **`ed25519-v1`**, carried in header `X-Lumenark-Alg`; only this value is
accepted in M1 (identity spec: algorithm fixed, documented, versioned).

Headers on every authenticated request:

- `X-Lumenark-Key-Id` — uuid of the `device_keys` row
- `X-Lumenark-Timestamp` — unix seconds
- `X-Lumenark-Nonce` — random, ≥128 bits, hex
- `X-Lumenark-Signature` — base64 Ed25519 signature

Canonical string that gets signed:

```text
ed25519-v1\n<METHOD>\n<PATH>\n<TIMESTAMP>\n<NONCE>\n<SHA256-HEX of request body>
```

`PATH` is the original request path as the client sees it (including any
`/api/v1` prefix), before router nesting strips prefixes — the API reads it
from axum's `OriginalUri` extension.

Verification steps, in order: key exists and `revoked_at` is null → alg supported →
`|now − timestamp| ≤ 300 s` (handles clock skew; clients need rough NTP sync) → nonce
not already stored for this key (insert; unique violation = replay → reject) →
signature verifies against the stored public key.

Rationale: simple to implement identically in the Hub and later in the Lumenark
desktop app; stateless apart from the nonce store; timestamp + nonce gives replay
protection without server-side sessions. Alternative considered: RFC 9421 HTTP Message
Signatures — more standard but heavier; revisit if interop needs arise.

## 5. Device keys and enrollment

Ed25519 keypairs. **Key generation happens on the client** (the Lumenark app); the Hub
only ever receives public keys — private keys never transit the server (identity spec
ID-01, SEC-02). For M1 tests, `lumenark-hub-cli` generates keypairs locally.

`POST /api/v1/enroll` is open **only while `users` is empty**; the first key becomes
the owner user's first device key. Afterwards it returns `403`. The response includes
the one-time recovery code (see §7) and a warning that losing all keys without it
locks the owner out (identity spec, recovery requirement). Known first-run race: on a
network-exposed fresh instance, anyone who reaches `/enroll` first becomes owner —
mitigated by the localhost default bind, rate limiting, and deployment docs
(proposal open point 3).

## 6. Pairing codes

- Format: 20 characters Crockford base32 (~100 bits), displayed in groups of 4.
- Single-use; expires 10 minutes after creation; max 5 redemption attempts, then the
  code is invalidated; endpoint rate-limited (§8).
- Only the SHA-256 hash is stored. Redeeming registers a new `device_keys` row for the
  same user — paired keys have the same owner capabilities (identity spec).
- Revocation: any active key of the owner user may revoke any key of that user,
  effective immediately. Revoking the **last** active key is allowed but forces the
  recovery flow (§7) — documented in the API docs.

## 7. Recovery

At enrollment the Hub generates a recovery code: 26 characters Crockford base32
(~130 bits), returned **exactly once** in the enroll response, stored as a SHA-256
hash, single-use. `POST /api/v1/recover` with the code and a new public key: verifies
the code is unused, marks it used, revokes all existing keys of the user, and
registers the new key. This is the only way back after losing every device key
(identity spec, owner key recovery).

## 8. Rate limiting and audit log

Token-bucket rate limiting (per IP and per key) on `/enroll`, `/pair`, `/recover`,
and `/pairing-codes` — proposal: 10 requests/minute per bucket (platform spec, rate
limiting). Middleware candidate: `governor`/`tower-governor` (license review §10).

Audit log writes (platform spec, audit log): `enroll`, `pair`, `pairing_code_created`,
`key_revoked`, `recover` — with actor key id (or null for pre-auth enroll/recover),
target, timestamp, and JSON details.

## 9. Configuration and deployment notes

Environment configuration: `HUB_DATABASE_URL` (required), `HUB_BIND_ADDR` (default
`127.0.0.1:8080`), optional `HUB_RATE_LIMIT_PER_MIN`. Localhost default bind; TLS
termination via reverse proxy is documented in M6 — direct non-localhost exposure
without TLS is a documented deployment error until then (proposal open point 1).
`/api/v1/health` supports later container orchestration (M6).

## 10. Dependencies and license review

Candidate crates (all require a review entry in `docs/dependencies.md` per
[licensing rules](../../../docs/licensing.md) **before** their tasks are checked off —
AGENTS.md rule): `axum`, `tokio`, `sqlx`, `ed25519-dalek`, `sha2`, `base64`, `uuid`,
`serde`/`serde_json`, `governor`/`tower-governor`, `tracing`, `thiserror`.
`docs/dependencies.md` is created by this change; the `NOTICE` generator arrives with
M6 packaging.
