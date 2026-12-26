# Tasks: M1 — Core server & identity

Implementation tasks for [proposal.md](proposal.md) / [design.md](design.md). Check
off during the apply phase only, after the proposal is approved. Spec references in
parentheses.

## Workspace & governance

- [x] Create the Cargo workspace with the crates from design §1; enforce dependency direction `app → api → identity → db → core`
- [x] Add `rustfmt.toml` / `clippy.toml` mirroring Lumenark; extend `.github/workflows/docs-check.yml` with `cargo fmt --check`, `cargo clippy -- -D warnings`, and `cargo test` jobs
- [x] Create `docs/dependencies.md` with a license review entry for every dependency (design §10, [licensing rules](../../../docs/licensing.md)) — no task below may be checked off before its dependencies are reviewed

## Database (platform spec: PostgreSQL storage)

- [ ] `sqlx` pool and append-only migrations for all tables in design §3
- [ ] Migration behavior: fresh database migrates cleanly; a newer-schema database refuses startup with a clear error

## Identity (identity spec)

- [ ] Ed25519 public key storage and signature verification (`ed25519-v1`)
- [ ] `POST /api/v1/enroll`: first key becomes owner; closed (403) afterwards; returns the one-time recovery code; lockout warning documented
- [ ] `POST /api/v1/pairing-codes` + `POST /api/v1/pair`: single-use, 10-minute expiry, max 5 attempts, hashed storage only
- [ ] `GET /api/v1/keys` and `DELETE /api/v1/keys/{id}`: list and revoke; revocation effective immediately; last-key revocation forces the recovery flow
- [ ] `POST /api/v1/recover`: single-use recovery code; revokes old keys; registers the new owner key
- [ ] Audit log writes for all identity operations (platform spec: audit log)

## Authentication middleware (identity spec: request authentication)

- [ ] Signed-request verification per design §4: key lookup, revocation check, alg header, ±300 s timestamp window, nonce replay store with expiry cleanup
- [ ] Rate limiting on `/enroll`, `/pair`, `/recover`, `/pairing-codes` (platform spec: rate limiting)
- [ ] JSON error format on all routes; `GET /api/v1/health` unauthenticated

## Dev tooling & tests

- [ ] `lumenark-hub-cli`: local keypair generation and request signing for tests (never deployed; the Hub never generates production keys)
- [ ] Integration tests: enroll → pair → list → revoke → recover flows; replay rejection; expired pairing code; wrong signature; enroll closed after first owner
- [ ] Document the M1 API endpoints; update [roadmap](../../../docs/roadmap.md) status when tasks complete
