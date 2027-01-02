# Architecture Decisions

These decisions (ADRs) are **binding**. To deviate from one, write a new one that replaces it.

You do not need to read them all. The rules below are enough for most work. Read the whole
decision before you change something that it covers, because it also has the reasons and
what was tried before.

| ADR | Rule | Status |
|---|---|---|
| [001](001-apache-2-0-license.md) | Apache-2.0, the same license as Lumenark, and only dependencies that fit it | Accepted |
| [002](002-openspec-spec-driven-development.md) | OpenSpec propose → apply → archive; no implementation without an approved spec or active change | Accepted |
| [003](003-rust-backend-with-web-frontend.md) | Rust backend; browser-based web frontend for the gallery | Accepted |
| [004](004-self-hosted-postgresql-podman.md) | Self-hosted server; podman container or bare-metal installation with PostgreSQL | Accepted |
| [005](005-lightweight-key-based-identity.md) | Identity is a per-application generated key; no accounts or passwords; guests use display names — authentication mechanism superseded by ADR-012 | Superseded |
| [006](006-offline-first-sync-user-confirmed-conflicts.md) | Offline-first sync; conflicts are resolved only by user confirmation (overwrite server / stay out of sync / load from server), one or all | Accepted |
| [007](007-guest-contributions-are-per-author-annotations.md) | Guest comments merge into the owner's thread via the standard merge model; guest ratings/labels are per-author annotations and never overwrite the owner's own values without explicit adoption | Accepted |
| [008](008-shares-are-live-views.md) | A share is a live view of its source folder, project, or collection; membership changes propagate | Accepted |
| [009](009-gallery-server-rendered-rust-templates.md) | Gallery is server-rendered HTML from Rust templates; no TypeScript SPA or node toolchain | Accepted |
| [010](010-rendition-storage-local-filesystem.md) | Renditions are uploaded pre-rendered by the Lumenark app and stored on the local filesystem behind a trait; S3-compatible storage later | Accepted |
| [011](011-collaboration-file-lifecycle.md) | Collaboration files: deletion notices clean up local edits but never delete remote files; files live in TTL caches (default 1 day) and are re-fetchable on demand via Hub store-and-forward — points 1 and 3 superseded by ADR-013 | Partially superseded |
| [012](012-bearer-api-key-authentication.md) | Client-generated bearer API key (Authorization: Bearer header, Hub stores SHA-256 hash only); TLS mandatory for remote connections; supersedes ADR-005's signing mechanism | Accepted |
| [013](013-no-automatic-file-deletion.md) | Received collaboration files are never deleted automatically; opt-in per-project `propagate_file_deletion` with Hub-stamped `delete_files`; former members get `403 membership_ended` as the only end-of-access signal; replaces ADR-011 points 1 and 3 | Accepted |
| [014](014-default-stack-post-quantum-tls.md) | Default container stack bundles a TLS-terminating Caddy proxy offering hybrid X25519MLKEM768 (classical fallback) with a self-generated local-CA certificate by default; host networking default keeps peer-address enforcement; operator-provided setups own their encryption choices; OQ-14 unchanged | Accepted |

ADR-009 and ADR-010 were accepted with the M2 web-gallery change on 2026-12-27;
ADR-011 was accepted on 2026-12-27 while refining the M4 collaboration file model;
ADR-012 was accepted on 2026-12-27, replacing ADR-005's request-signing mechanism with
client-generated bearer API keys; ADR-013 was accepted on 2026-12-27 with the
desktop-client-support change, replacing ADR-011's points 1 and 3; ADR-014 was proposed
on 2027-01-01 with the `default-pq-tls-proxy` change and accepted on 2027-01-01
(owner approval recorded).
Open decisions that still need an ADR are listed in
[../roadmap.md](../roadmap.md#open-decisions) (original-file sync and collaboration
file-request details; share passwords, expiration policy, downloads/watermarking, and
notifications were decided on 2026-12-27 — see [../requirements.md](../requirements.md) §7).
