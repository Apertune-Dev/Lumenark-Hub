# Release Automation — Tasks

Apply phase plan (proposed; refine when applying). Convention: each slice is an
independently green PR (all five checks), PRs base `main` with locally cumulative
branches, merged in order. No implementation before this change is approved and merged
(ADR-002).

## Slice 1 — Release workflow: gate + packages + GitHub release (design §1–§2, §5–§6)

- [ ] `.github/workflows/release.yml`: tag trigger `v*`, gate job running the five
      checks on the tagged commit (postgres service container as in CI), build job
      running `scripts/build-packages.sh` (after `apt install rpm`), release job
      creating the GitHub release with `out/` artifacts attached
- [ ] Pre-release detection from the tag identifier (design §5); `--generate-notes`
      default (open point 6)
- [ ] Scoped `GITHUB_TOKEN` permissions per job (design §4); actions pinned per owner
      decision (open point 4)
- [ ] Dry run on a throwaway tag: gate → build → pre-release created with both
      packages; verify assets download; clean up test release/tag (design §9)
- [ ] `docs/versioning.md`: tag scheme (`vX.Y.Z` ↔ `hub_version`, pre-release
      identifiers)
- [ ] All five checks green

## Slice 2 — Registry publishing + docs (design §3, §8)

- [ ] Image job: build from `Containerfile`, push to `ghcr.io/apertune-dev/lumenark-hub`
      with the version tag (+ `latest` for full releases, per open points 2/3/5)
- [ ] Dry run: test-tag image pushed, pulls successfully, carries NOTICE; clean up
- [ ] `docs/deployment.md`: published-image quickstart (`podman pull ghcr.io/...`)
- [ ] `README.md`: install section points to releases page + ghcr
- [ ] All five checks green

## Slice 3 — Finale

- [ ] Merge the delta (`specs/platform/spec.md`) into `openspec/specs/platform/spec.md`
- [ ] Archive the change
      (`git mv openspec/changes/release-automation openspec/changes/archive/<date>-release-automation/`
      + update links)
- [ ] Roadmap updated per owner direction (open point 7: M8 milestone row per the M7
      precedent — confirm wording at finale)
- [ ] All five checks green

## Deferred (explicitly not in this change)

- Multi-arch images (open point 3)
- Build provenance attestations, package signing
- `:edge` images on main merges (open point 2 alternative)
- Curated release-notes files (open point 6 alternative)
- Tag protection rules (repo settings follow-up, design §4)
- crates.io publishing
