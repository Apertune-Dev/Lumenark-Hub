# Release Automation — Tasks

Apply phase plan (proposed; refine when applying). Convention: each slice is an
independently green PR (all five checks), PRs base `main` with locally cumulative
branches, merged in order. No implementation before this change is approved and merged
(ADR-002).

## Slice 1 — Release workflow: gate + packages + GitHub release (design §1–§2, §5–§6)

- [x] `.github/workflows/release.yml`: tag trigger `v*`, gate job running the five
      checks on the tagged commit (postgres service container as in CI), build job
      running `scripts/build-packages.sh` (after `apt install rpm`), release job
      creating the GitHub release with `out/` artifacts attached
- [x] Pre-release detection from the tag identifier (design §5); `--generate-notes`
      default (open point 6 — owner merged the proposal with the recommended options)
- [x] Scoped `GITHUB_TOKEN` permissions per job (design §4); actions pinned by full
      commit SHA (open point 4 — recommended option)
- [x] Dry run on throwaway tag `v0.0.0-rc.0` (pointing at the branch commit):
      gate passed, packages built on a clean ubuntu runner, pre-release created with
      both packages (auto-detected), `.deb` downloaded and validated with dpkg-deb;
      test release + remote tag + local tag all deleted afterwards (design §9)
- [x] `docs/versioning.md`: tag scheme (`vX.Y.Z` ↔ `hub_version`, pre-release
      identifiers)
- [x] All five checks green

## Slice 2 — Registry publishing + docs (design §3, §8)

- [x] Image job: build from `Containerfile`, push to `ghcr.io/apertune-dev/lumenark-hub`
      with the version tag (+ `latest` for full releases, per open points 2/3/5)
- [x] Dry run: test-tag image pushed, pulls successfully, carries NOTICE; clean up
      Verified 2026-12-27: pipeline green, image pushed to ghcr, anonymous pull
      succeeded after the owner made the package public, NOTICE confirmed inside
      the image; GitHub pre-release + remote/local tags deleted. Deferred by
      owner decision: the throwaway 0.0.0-rc.1 image remains in ghcr (it is the
      package's only version — deleting the whole package is safe, it is
      recreated on the first real tag).
- [x] `docs/deployment.md`: published-image quickstart (`podman pull ghcr.io/...`)
- [x] `README.md`: install section points to releases page + ghcr
- [x] All five checks green

## Slice 3 — Finale

- [x] Merge the delta (`specs/platform/spec.md`) into `openspec/specs/platform/spec.md`
- [x] Archive the change
      (`git mv openspec/changes/release-automation openspec/changes/archive/<date>-release-automation/`
      + update links)
- [x] Roadmap updated per owner direction (open point 7: M8 milestone row per the M7
      precedent — confirm wording at finale)
- [x] All five checks green

## Deferred (explicitly not in this change)

- Multi-arch images (open point 3)
- Build provenance attestations, package signing
- `:edge` images on main merges (open point 2 alternative)
- Curated release-notes files (open point 6 alternative)
- Tag protection rules (repo settings follow-up, design §4)
- crates.io publishing
