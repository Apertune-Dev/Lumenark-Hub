# AGENTS.md — Lumenark Hub

Rules for AI coding agents. This file is always loaded, so it only contains what every task
needs. Everything else is in the document for the task (see [What to read](#what-to-read)).

**Lumenark Hub** is the self-hosted companion server for
[Lumenark](https://github.com/Apertune-Dev/Lumenark): a Rust backend with PostgreSQL that
provides a web gallery of web-sized images, permission-based share links with expiration,
and offline-first collaboration sync between Lumenark applications.
[`docs/roadmap.md`](docs/roadmap.md) says what works, what is next, and what is missing.

**Current stage: planning.** The repository contains documentation and requirements only.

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

## Commands

Run both before calling a change done. CI (`.github/workflows/docs-check.yml`) runs the
same checks.

```bash
python3 scripts/check_docs.py
python3 -m unittest discover -s scripts -p 'test_*.py' -v
```

The first finds broken links, spec domains missing from their indexes, ADRs missing from
the decisions index, and specs that violate the OpenSpec Requirement/Scenario format. If
it is wrong about something, fix it with a test in `scripts/test_check_docs.py`.

Once implementation starts, this section SHALL also list the Rust checks (`cargo fmt`,
`cargo clippy`, `cargo test`), mirroring Lumenark, and CI SHALL run them too.
