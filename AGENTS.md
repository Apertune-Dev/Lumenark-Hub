# AGENTS.md — Lumenark Hub

Rules for AI coding agents. This file is always loaded, so it only contains what every task
needs. Everything else is in the document for the task (see [What to read](#what-to-read)).

**Lumenark Hub** is the self-hosted companion server for
[Lumenark](https://github.com/Apertune-Dev/Lumenark): a Rust backend with PostgreSQL that
provides a web gallery of web-sized images, permission-based share links with expiration,
and offline-first collaboration sync between Lumenark applications.
[`docs/roadmap.md`](docs/roadmap.md) says what works, what is next, and what is missing.

**Current stage:** see [`docs/roadmap.md`](docs/roadmap.md) — it is the only place where
project status is recorded.

## Never

- **Never write implementation code** without an approved spec or an active OpenSpec change
  (ADR-002). Documentation changes are always allowed.
- **Never change or replace the license.** The project is Apache-2.0, the same as Lumenark
  (ADR-001).
- **Never serve or transfer original photo files** through the gallery, and never modify
  originals. Web-sized renditions only; original-file sync is default-off and needs an
  explicit owner opt-in per project.
- **Never introduce accounts, passwords, or email-based identity.** Identity is a
  per-application keypair (ADR-005).
- **Never resolve a sync conflict silently.** The user confirms overwrite-server,
  stay-out-of-sync, or load-from-server, per item or in bulk (ADR-006).
- **Never commit** API keys, tokens, private keys, or other secrets.
- **Never commit to `main`.** Every change is a pull request from its own branch.
- **Never add a crate to the workspace** outside of an approved change.
- **Never add a dependency, font, or other asset** without a license review entry per
  [`docs/licensing.md`](docs/licensing.md). Prefer pure Rust with an Apache-2.0-compatible
  license.
- **Never deviate from a decision** in [`docs/decisions/`](docs/decisions/README.md)
  without a new ADR that replaces it.
- **Never record project status** outside of [`docs/roadmap.md`](docs/roadmap.md).
- **Never decide an open question silently** (frontend framework, rendition storage,
  original-file sync, share passwords, expiration policy — see
  [roadmap open decisions](docs/roadmap.md#open-decisions)). Write an ADR or ask.

If a spec or decision seems wrong, say so. Do not change the approach silently.

## Where code goes

| Code | Place |
|---|---|
| Domain types and pure logic, no I/O | `lumenark-hub-core` |
| SQL, migrations, queries | `lumenark-hub-db` |
| Rendition file storage (trait + filesystem implementation) | `lumenark-hub-storage` |
| Enrollment, pairing, recovery, signature verification | `lumenark-hub-identity` |
| HTTP routes, middleware, error format | `lumenark-hub-api` |
| Binary wiring and configuration | `lumenark-hub-app` |
| Dev-only key generation and request signing | `lumenark-hub-cli` |

Dependencies flow one way: `app → api → identity → db → storage → core` (M1 design §1,
extended with the storage crate in M2), enforced by `scripts/check_docs.py` in CI.

## What to read

| Task | Read first |
|---|---|
| Any implementation task | `openspec/project.md`, the relevant `openspec/specs/<domain>/spec.md`, and the ADRs in `docs/decisions/` |
| Change a requirement | `docs/requirements.md` and the normative spec it maps to (the spec wins on disagreement) |
| Change architecture or deployment | `docs/architecture.md`, ADR-003, ADR-004 |
| Work on identity or sharing | `openspec/specs/identity/spec.md`, `openspec/specs/sharing/spec.md`, ADR-005 |
| Work on sync or conflicts | `openspec/specs/sync/spec.md`, ADR-006, and Lumenark's `docs/photo-comments.md` for the stable-ID/revision/tombstone model |
| Add a dependency or asset | `docs/licensing.md` |
| Check project status | `docs/roadmap.md` (the only status source) |
| Check what users can do, and what to try after a change | `docs/feature-map.md` |

## Commands

Run all five before calling a change done. CI (`.github/workflows/docs-check.yml`) runs
the same checks.

```bash
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace --all-targets
python3 scripts/check_docs.py
python3 -m unittest discover -s scripts -p 'test_*.py' -v
```

The Rust checks mirror Lumenark. The Python checks find broken links, spec domains
missing from their indexes, ADRs missing from the decisions index, specs that violate
the OpenSpec Requirement/Scenario format, crate dependencies that violate the
one-way direction (M1 design §1), container images referenced by the deployment stack
that are missing from the Bundled assets record (`docs/dependencies.md`), and — when
run with `--release-tag` by the release gate — release tags that do not match the
workspace version in `Cargo.toml` (docs/versioning.md). If a check is wrong about
something, fix it with a test in `scripts/test_check_docs.py`. While working, test one
crate with `cargo test -p <crate>`.

Database slices need a dev PostgreSQL (CI provides one as a service):

```bash
podman run -d --name lumenark-hub-pg -e POSTGRES_USER=hub -e POSTGRES_PASSWORD=hub \
  -e POSTGRES_DB=lumenark_hub -p 55432:5432 docker.io/library/postgres:18-alpine
export DATABASE_URL=postgres://hub:hub@localhost:55432/lumenark_hub
```

## Done means proven

Code that compiles and passes its own tests can still do nothing for the user. A change is
done when all of this is true:

1. **Every scenario has a proof:** a test that fails without the change, or a try against
   the running server. For a bug, first reproduce it, and see its new test fail.
2. **What users can see or touch was used like they would.** For the Hub that means the
   running server: start the dev PostgreSQL (see [Commands](#commands)) and the app
   (below), then make the requests a Lumenark client or a gallery visitor would make —
   `curl` against the endpoints in [`docs/api.md`](docs/api.md), or the gallery pages in a
   browser — covering the rows of [`docs/feature-map.md`](docs/feature-map.md) that the
   change touches. Start at the client's first request, not at the function behind it. A
   new main task of users gets a row there.
3. **Somebody else judged it.** Whoever writes a change does not grade it. Commit it, and
   give it to a new agent or session with the skill
   [`review-change`](.agents/skills/review-change/SKILL.md): it gets the branch, the task,
   and all corrections in the words of the user, but not your explanations. It reports, you
   fix, and it looks again, until nothing is left that must be fixed. If you cannot start
   one, say in the pull request that nobody else reviewed it.
4. **Every correction became a check.** When the user, a review, or CI corrects you, add
   what would have caught it in the same pull request: a test, or else a lint in
   `clippy.toml`, or else a rule in `scripts/check_docs.py` with its test in
   `scripts/test_check_docs.py`.
5. **The pull request says what was not tried.** Never write that something works if you
   only expect it to.

The files decide what may be left out, and not the author. Without a change in `crates/`,
`packaging/`, `Containerfile`, `compose.yaml`, `Cargo.toml`, or `Cargo.lock`, a change needs
no try of the running server, but a changed tool in `scripts/` must be used for its job,
also by the reviewer. Corrections of typos in comments and documents need neither. The pull
request names what was left out and why, and the reviewer says whether that is right.

Trying the running server locally (the app runs its own migrations on start):

```bash
HUB_DATABASE_URL=postgres://hub:hub@localhost:55432/lumenark_hub \
HUB_BIND_ADDR=127.0.0.1:8080 \
cargo run -p lumenark-hub-app
# Then, as a client or visitor would:
curl -s http://127.0.0.1:8080/api/v1/version
curl -s http://127.0.0.1:8080/api/v1/health
```
