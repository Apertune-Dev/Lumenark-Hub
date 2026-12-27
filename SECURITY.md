# Security Policy

## Supported versions

Lumenark Hub is pre-1.0. Security fixes are applied to the `main` branch and
released as new tags; only the latest release is supported.

| Version | Supported |
|---|---|
| Latest release (currently `v0.1.1-alpha1`, pre-release) | yes |
| Older releases | no — please upgrade |
| `main` branch (development) | yes |

## Reporting a vulnerability

**Please do not report security vulnerabilities through public GitHub issues,
discussions, or pull requests.**

Use [GitHub Private Vulnerability Reporting](https://github.com/Apertune-Dev/Lumenark-Hub/security/advisories/new)
(enabled for this repository) to open a private advisory. Include:

- the Hub version (`GET /api/v1/version` → `hub_version`) and how you installed
  it (container image, .deb/.rpm package, or from source)
- steps to reproduce, and the impact you observed or expect
- optionally, a suggested fix

This is a pre-release, best-effort project: we will acknowledge and
investigate reports as quickly as we can, coordinate disclosure with you, and
credit you in the advisory unless you prefer to remain anonymous. Fixes ship
as new release tags; if a fix requires operator action (for example key
rotation), the release notes will say so.

## Scope

**In scope:** this repository — the Hub server and its API, the container
image, the .deb/.rpm packages, and the release pipeline.

**Out of scope:**

- the Lumenark desktop client — report issues in
  [Apertune-Dev/Lumenark](https://github.com/Apertune-Dev/Lumenark)
- third-party dependencies — report them upstream (Dependabot is enabled here
  for tracking)
- volumetric denial of service, physical access, and social engineering
- exposure caused solely by operator misconfiguration that contradicts the
  documented deployment guidance (documentation gaps themselves are in scope)

## Security posture

A summary of the application's security design; the linked documents are
authoritative.

- **Identity without accounts.** No usernames, passwords, or email addresses.
  Clients generate bearer API keys (64 hex characters); the Hub stores only
  their SHA-256 hashes. Share tokens and pairing/recovery codes are likewise
  stored only as hashes; pairing and invitation codes are single-use and
  expiring. (ADR-005, ADR-012)
- **Transport security.** HTTPS is required for every non-localhost
  connection: plain HTTP from non-loopback peers is refused with
  `426 tls_required` (`HUB_REQUIRE_TLS`, default on). TLS is terminated by a
  same-host reverse proxy — see the deployment guide's TLS topologies.
- **Rate limiting.** Per-peer-IP limits for requests without a valid key
  (default 10/min, including failed authentication) and per-key limits for
  authenticated requests (default 600/min); failures from one address never
  block valid keys from it. Every `429` carries `Retry-After`. The Hub
  deliberately ignores `X-Forwarded-For`. SSE event streams are bounded per
  key (`HUB_MAX_EVENT_STREAMS_PER_KEY`).
- **Authorization.** Gallery visitors hold tiers (`read`, `comment`,
  `comment+rate`); project members hold roles (`view`, `comment+rate`,
  `edit`) enforced at push time, so offline changes made before a downgrade
  are refused. Administrative operations — the audit log, recovery-code
  rotation, project/collection/share creation — are Hub-owner only.
- **Audit logging.** Security-relevant events are recorded in the database and
  readable via `GET /api/v1/audit` (Hub owner only). Secrets — keys, codes,
  tokens — are never logged.
- **File handling.** Renditions and relay copies live on the server's local
  filesystem; relay copies are deleted after delivery or after their TTL.
  Client computers never delete received files automatically (ADR-013); the
  only server answer that authorizes a client to offer deletion is
  `403 membership_ended`.
- **Supply chain.** `Cargo.lock` is committed and authoritative; Dependabot is
  enabled; releases are built by a gated CI pipeline from tagged commits only
  after the full check suite passes; container images run as a non-root user
  and packages install a hardened systemd unit.

## Security-related documentation

- [docs/deployment.md](docs/deployment.md) — TLS topologies, hardening, environment variables
- [docs/api.md](docs/api.md) — authentication and authorization reference
- [docs/backup-restore.md](docs/backup-restore.md) — backups are sensitive; protect them accordingly
- [ADR-005: lightweight key-based identity](docs/decisions/005-lightweight-key-based-identity.md)
- [ADR-012: bearer API-key authentication](docs/decisions/012-bearer-api-key-authentication.md)
- [ADR-013: no automatic file deletion](docs/decisions/013-no-automatic-file-deletion.md)
