# API Versioning Policy

This document is the versioning contract between Lumenark Hub and Lumenark
client applications (platform spec COMP-01; M6 slice 2–3, OQ-17).

## Version report

`GET /api/v1/version` is **public** (no authentication, rate-limited like
`/health`) and returns:

```json
{ "api_version": "1", "hub_version": "0.1.1-alpha1" }
```

- `api_version` — the stable API major, matching the `/api/v1` URL prefix.
  Clients compare this against the set of majors they support.
- `hub_version` — the Hub crate version (`CARGO_PKG_VERSION` at build time).
  Informational: useful in bug reports and fleet inventories; clients must
  not gate features on it.

A client that does not support the reported `api_version` SHALL report the
mismatch clearly to the user (naming the Hub version and the supported
majors) instead of failing opaquely — the platform spec's
version-mismatch scenario.

## Compatibility rules

- **`/api/v1` is stable.** Breaking changes (removed or reshaped endpoints,
  changed error codes, tightened validation that rejects previously accepted
  requests) ship under a new major prefix such as `/api/v2`.
- **Deprecation window:** when a new major ships, the previous major keeps
  being served for at least one minor Hub release, documented in
  `docs/roadmap.md` and the release notes, so clients can migrate.
- **Additive changes are minor:** new endpoints, new optional request
  fields, and new response fields are added under the existing major without
  a version bump. Clients must ignore unknown response fields.
- **Error codes are part of the contract:** a stable machine-readable
  `code` (see `docs/api.md`) may gain new values in minor releases; existing
  values are never reused with a different meaning.

## Documented exceptions (desktop-client-support, H8)

Two H8 changes go beyond strictly additive shaping and are documented here
as explicit exceptions, per the owner's decision to keep the 0.1.x line:

- **`file_cache_ttl_seconds` is deprecated.** The field is still accepted in
  project create/PATCH requests but ignored (no effect on file lifecycle;
  received files are never deleted automatically — ADR-013), and project
  responses always return it as `null` instead of an integer. No released
  client used the field.
- **Former members get `403 membership_ended` instead of `404`.** After
  access to a project has ended (member removed, left, or project deleted),
  project requests from the former member answer `403` with the new code
  `membership_ended`. Strangers still get `404` (no existence leak), and
  re-invitation restores normal answers. This is the only answer that
  authorizes a client to offer deleting received files (ADR-013).

## Client responsibilities

- Each Lumenark application release documents the Hub `api_version` majors
  it supports in the Lumenark repository (its own OpenSpec change records
  the bump).
- Clients check `/api/v1/version` on first connect and after Hub upgrades
  reported by sync errors, and surface mismatches per the rule above.

## Hub responsibilities

- The Hub records every API-affecting change in `docs/api.md` and, for
  breaking changes, in a new OpenSpec change with a migration plan.
- `api_version` only changes when a new major prefix is introduced; the
  string is a constant in `crates/lumenark-hub-api/src/routes.rs`.

## Release tags

Hub releases are cut as git tags `vX.Y.Z` pointing at a `main` commit; the tag
version matches the workspace `version` in `Cargo.toml` (reported as
`hub_version` by `GET /api/v1/version`). Tags carrying a pre-release identifier
(`rc`, `beta`, `alpha`, `pre` — for example `v0.1.1-alpha1`) publish GitHub
**pre-releases**; plain `vX.Y.Z` tags publish full releases. Package versions
carry the same identifier with `-` mapped to `~` (for example `0.1.1~alpha1`,
for both the `.deb` and the `.rpm`): RPM `Version` cannot contain `-` at all,
and in Debian a hyphen would split off a revision that sorts *after* the final
release. The `~` form sorts before the final release in both dpkg and rpm, so
upgrades from a pre-release to the final work. `hub_version` and the container
image tag keep the full identifier (`0.1.1-alpha1`). GitHub sanitizes `~` to
`.` in release asset *filenames* on upload (observed on the v0.1.1-alpha1
release: the .deb downloads as `lumenark-hub_0.1.1.alpha1_amd64.deb`), while
the packages' internal `Version` fields keep the `~` form and local builds via
`scripts/build-packages.sh` produce the `~` filenames. The release
pipeline (`.github/workflows/release.yml`) runs the project's checks on the
tagged commit and publishes only when they pass; the gate includes
`scripts/check_docs.py --release-tag <tag>`, which fails when the tag does
not equal `v` + the workspace `version` in `Cargo.toml`, so a tag cut before
the version bump cannot publish packages labeled with the previous version.
Packages are built by
`scripts/build-packages.sh`, the same script operators can run locally, and the
container image is published to the project registry (see
`docs/deployment.md`).
