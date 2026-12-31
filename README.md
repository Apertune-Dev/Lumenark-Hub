# Lumenark Hub

[![CI](https://github.com/Apertune-Dev/Lumenark-Hub/actions/workflows/docs-check.yml/badge.svg)](https://github.com/Apertune-Dev/Lumenark-Hub/actions/workflows/docs-check.yml)
[![License](https://img.shields.io/badge/license-Apache--2.0-blue.svg)](LICENSE)
[![Status](https://img.shields.io/badge/status-M1–M10%20complete-brightgreen.svg)](docs/roadmap.md)

**Self-hosted companion server for [Lumenark](https://github.com/Apertune-Dev/Lumenark)** —
web galleries, permission-based share links, and offline-first collaboration sync between
Lumenark applications.

> **Status:** the Hub roadmap is **complete** — M1 (core server & identity), M2 (web
> gallery), M3 (sharing), M3.5 (bearer API key auth), M4 (collaboration & sync),
> M5 (conflict resolution), M6 (packaging & docs), M7 (change notifications:
> server-sent SSE hints so clients pull immediately on edits), M8 (release
> automation), M9 (desktop client support), and M10 (push serialization & stream
> connections) are implemented, tested, and
> archived. Remaining work is Lumenark desktop-app scope (sync client, dialogs), tracked
> in the Lumenark repository. See [docs/roadmap.md](docs/roadmap.md).

## Highlights

- **Web gallery** — folders, projects, and collections shared as web-sized images,
  viewable in any browser without an account
- **Granular share permissions** — read-only, comment, or comment + rating & color tags,
  with an expiration date on every share
- **Named guest contributions** — visitors are asked for a display name before their first
  comment, rating, or color tag (local attribution, not a login)
- **Collaboration API** — shared projects that other Lumenark applications can edit, with
  edits synced over the network to every allowed user
- **Lightweight key-based identity** — each Lumenark application generates its own
  random API key (bearer credential, ADR-012); no passwords, no email accounts
- **Offline-first sync** — all changes are written to local storage first and synced when
  the network allows; when sync conflicts occur, the Lumenark user confirms per item or in
  bulk whether to overwrite the server, stay out of sync, or load the server version
- **Self-hosted** — pre-built container images on
  [ghcr.io](https://github.com/Apertune-Dev/Lumenark-Hub/pkgs/container/lumenark-hub),
  .deb/.rpm packages on the
  [releases page](https://github.com/Apertune-Dev/Lumenark-Hub/releases), or build from
  source on your own hardware with PostgreSQL

## Relationship to Lumenark

[Lumenark](https://github.com/Apertune-Dev/Lumenark) is the open-source, cross-platform RAW
photo editor and digital asset manager (desktop application, Rust). Its catalog, ratings,
color labels, comments, and non-destructive edit graphs are the data this Hub shares and
syncs. Lumenark explicitly leaves networking, accounts, and real-time synchronization out
of the desktop app — Lumenark Hub fills that gap as a separate, optional server.

Lumenark Hub follows the same project conventions as Lumenark: Apache-2.0 licensing,
[OpenSpec](https://openspec.dev) spec-driven development, and binding architecture
decisions (ADRs).

## Contributing

We welcome testing, code, documentation, design, and community support. Read the
[contribution guide](.github/CONTRIBUTING.md) for issue and discussion channels,
the pull-request workflow, the Apache-2.0 contribution license grant, and how
project decisions are made. Community interactions are governed by the
[code of conduct](CODE_OF_CONDUCT.md).

## Documentation

| Document | Description |
|---|---|
| [`docs/vision.md`](docs/vision.md) | Project vision, principles, success criteria |
| [`docs/requirements.md`](docs/requirements.md) | **Functional and non-functional requirements** |
| [`docs/architecture.md`](docs/architecture.md) | Technical architecture, components, sync protocol |
| [`docs/api.md`](docs/api.md) | **HTTP API reference** — endpoints, auth, errors |
| [`docs/deployment.md`](docs/deployment.md) | **Installation & operation** — container, Quadlet, .deb/.rpm, TLS termination |
| [`docs/backup-restore.md`](docs/backup-restore.md) | Backup/restore procedures + verify-a-restore checklist |
| [`docs/versioning.md`](docs/versioning.md) | API versioning policy |
| [`docs/licensing.md`](docs/licensing.md) | License rules and notice obligations |
| [`docs/dependencies.md`](docs/dependencies.md) | License-reviewed dependency record (feeds `NOTICE`) |
| [`docs/roadmap.md`](docs/roadmap.md) | **Current status**, milestones, open decisions |
| [`docs/feature-map.md`](docs/feature-map.md) | What users do with the Hub, and what to try after a change |
| [`docs/decisions/`](docs/decisions/README.md) | **ADRs** — binding architectural decisions, with an index |
| [`AGENTS.md`](AGENTS.md) | **Start here for AI agents** — rules, and what to read for each task |

## Specifications (OpenSpec)

This project uses [OpenSpec](https://openspec.dev) for spec-driven development.
All normative requirements live in [`openspec/specs/`](openspec/specs/):

| Domain | Spec |
|---|---|
| Platform & licensing | [`platform`](openspec/specs/platform/spec.md) |
| Identity & authentication | [`identity`](openspec/specs/identity/spec.md) |
| Web gallery | [`web-gallery`](openspec/specs/web-gallery/spec.md) |
| Sharing & permissions | [`sharing`](openspec/specs/sharing/spec.md) |
| Collaboration | [`collaboration`](openspec/specs/collaboration/spec.md) |
| Synchronization & conflicts | [`sync`](openspec/specs/sync/spec.md) |

Workflow: **propose → apply → archive**. See [`openspec/project.md`](openspec/project.md).

## Tech Stack

- **Backend:** Rust (matching the Lumenark ecosystem), axum + PostgreSQL (sqlx)
- **Frontend:** server-rendered Rust templates (maud, ADR-009) — the gallery works
  in any browser without JavaScript
- **Deployment:** pre-built container image (`ghcr.io/apertune-dev/lumenark-hub`,
  published by the tag-triggered release pipeline) or build your own (`Containerfile`,
  `compose.yaml`, Quadlet units); bare-metal .deb/.rpm packages from the
  [releases page](https://github.com/Apertune-Dev/Lumenark-Hub/releases) with a hardened
  systemd unit — see [docs/deployment.md](docs/deployment.md)

## License

Apache-2.0 — the same license as Lumenark. See [`docs/licensing.md`](docs/licensing.md)
for the rules that apply to dependencies, assets, and notices.
