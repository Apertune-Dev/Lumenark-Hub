# Release Automation — Proposal

## Why

Releases are currently manual: build on a developer machine, tag, upload artifacts by
hand. The 0.1.0 pre-release (tag `v0.1.0`, 2026-12-27) worked, but the process is slow,
machine-dependent (the `.rpm` carries a `.fc45` dist tag from the build host), produces
no published container image, and depends on one person's machine being correctly
configured. "Registry publishing / CI release pipelines" was explicitly deferred in the
M6 and M7 changes; this proposal takes it on.

## What Changes

- **New requirement in the `platform` spec** (delta in `specs/platform/spec.md`):
  Automated Release Publishing — a version tag SHALL trigger a gated pipeline that
  builds packages with the repo's own script, publishes the GitHub release with
  artifacts, and pushes the container image to the project registry.
- **New workflow** (design §1): `.github/workflows/release.yml`, triggered by version
  tags, gating on the project's five checks before publishing anything.
- **Registry publishing** (design §3): the container image is pushed to
  `ghcr.io/apertune-dev/lumenark-hub` with the version tag (and `latest` for full
  releases), so operators can `podman pull` instead of building.
- **Docs** (design §8): deployment/README/versioning updated for published images and
  the tag scheme.

## Cost (verified against GitHub billing docs, 2026-12-27)

- Standard GitHub-hosted runners in **public repositories are free** — this repo is
  public, so build minutes cost $0. Larger runners are billed even for public repos;
  the workflow uses standard runners only.
- Release assets attached to GitHub releases are not billed.
- GHCR storage/egress for public images is currently free per GitHub's Packages
  billing documentation; GitHub has signaled possible future charges with advance
  notice (≥30 days) — re-check before relying on it long-term.

## Non-goals

- Multi-arch images (open point 3 — amd64 first).
- Build provenance attestations and package signing (deferred; possible follow-up).
- crates.io publishing (the Hub is an application, not a library).
- Curated changelog automation beyond `--generate-notes` (open point 6).
- Changes to the Hub binary itself.

## Open points (owner review before merge)

1. **Trigger:** version tag push `v*` only (recommended) vs also manual
   `workflow_dispatch`.
2. **Registry cadence:** ghcr.io on version tags (recommended) vs also `:latest` /
   `:edge` images on every main merge vs no registry yet.
3. **Architectures:** amd64 only first (recommended) vs multi-arch amd64+arm64
   (slower emulated builds or paid/native arm64 runners).
4. **Action pinning:** the release workflow pins actions by full commit SHA
   (recommended for a publishing pipeline) vs tag-pinned like the existing CI
   workflow.
5. **Pre-release handling:** tags with a pre-release identifier (e.g. `v0.2.0-rc.1`)
   automatically create GitHub **pre-releases** and skip the `latest` image tag
   (recommended).
6. **Release notes:** `gh release create --generate-notes` as the default, editable
   after publishing (recommended) vs a curated notes file kept in the repo.
7. **Milestone recording:** per the M7 precedent, the finale would add an **M8**
   milestone row — confirm wording at finale time.
