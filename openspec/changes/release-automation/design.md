# Release Automation — Design

Hub-side design for the CI release pipeline and registry publishing. Section numbers
refer to the proposal's open points.

## 1. Workflow shape

`.github/workflows/release.yml`, triggered on push of tags matching `v*` (open
point 1: manual dispatch alternative).

```
tag v* pushed
  → gate: the project's five checks on the tagged commit
      (fmt, clippy -D warnings, workspace tests with the postgres
      service container, check_docs + NOTICE --check, script unittests)
  → build: ubuntu-latest, apt install rpm, run scripts/build-packages.sh
  → release: gh release create <tag> out/*.{deb,rpm}
             (--prerelease when the tag carries a pre-release identifier,
             design §5; --generate-notes, open point 6)
  → image: docker build -f Containerfile, push to ghcr.io (design §3)
```

Any gate failure stops the pipeline before anything is published. The gate reuses the
existing CI steps verbatim so "green on main" and "releasable" cannot drift apart.

## 2. Single source of truth for packages

The pipeline runs **`scripts/build-packages.sh` unmodified** (after
`sudo apt-get install -y rpm` so rpmbuild exists on the ubuntu runner). The script
already: builds `--release --locked`, stages the filesystem layout, produces both
package formats, and prints content listings. Local releases keep working identically;
CI adds no second packaging implementation that could drift. The script's tool check
fails loudly if a tool is missing.

Note: on ubuntu runners `%{?dist}` is unset, so CI-built `.rpm` files carry no dist
tag (e.g. `lumenark-hub-0.1.0-1.x86_64.rpm`) — cleaner for distribution than the
local `.fc45` build; the release notes should say which build produced an artifact.

## 3. Registry publishing (ghcr.io)

- Image: `ghcr.io/apertune-dev/lumenark-hub` (ghcr requires lowercase).
- Tags: the version tag (`0.1.0`, stripped of the leading `v`) always; `latest` only
  for full releases (design §5). Open point 2: also publishing `:edge` on main merges.
- Build with the repo's `Containerfile` (docker-compatible; docker is preinstalled on
  GitHub ubuntu runners). Login with the automatic `GITHUB_TOKEN`;
  `permissions: packages: write` scoped to the image job only.
- Open point 3: amd64 only first. Multi-arch later via buildx+QEMU (slow) or native
  arm64 runners.
- Open point 2 alternative: no registry yet — the workflow then only creates the
  GitHub release with packages.

## 4. Security

- `GITHUB_TOKEN` permissions scoped per job: `contents: write` only in the release
  job, `packages: write` only in the image job, `contents: read` elsewhere. No other
  secrets are needed (ghcr accepts GITHUB_TOKEN).
- Open point 4: pin every action in the release workflow by full-length commit SHA
  (supply-chain hygiene for a publishing pipeline); the existing CI workflow stays
  tag-pinned unless the owner wants both changed.
- The gate runs on the tagged commit itself, so a tag cannot publish an untested
  commit. Tag protection rules (restricting who may push `v*` tags) are a repo
  settings action, noted here as a recommended follow-up, not part of this change.
- Published artifacts include the generated `NOTICE` (platform spec licensing
  scenario) — the packaging script already stages it; the image `COPY`s it.

## 5. Pre-release handling (open point 5)

- Tag with a pre-release identifier (`rc`, `beta`, `alpha`, `pre` — e.g.
  `v0.2.0-rc.1`) → `gh release create --prerelease`, and the image gets only the
  version tag (no `latest`).
- Plain `vX.Y.Z` → full release, image also tagged `latest`.
- This matches how `v0.1.0` was published manually (pre-release flag set by hand).

## 6. Release notes (open point 6)

Default: `gh release create --generate-notes` (auto-generated from PRs/commits),
editable by the owner after publishing — the same workflow that produced the 0.1.0
notes manually. Alternative: a curated notes file in the repo (e.g.
`docs/releases/<version>.md`) that the workflow prefers when present.

## 7. Cost guardrails

Standard runners only (free for this public repo — proposal "Cost"); no larger
runners; no paid add-ons. GHCR usage re-checked against GitHub's Packages billing page
before each release season (future charges possible with advance notice).

## 8. Docs updates at apply time

- `docs/deployment.md`: published-image quickstart (`podman pull
  ghcr.io/apertune-dev/lumenark-hub:0.1.0`) alongside build-from-source.
- `README.md`: install section points to the releases page and ghcr.
- `docs/versioning.md`: tag scheme — `vX.Y.Z` maps to `hub_version`; pre-release
  identifiers map to GitHub pre-releases.

## 9. Testing strategy (apply phase)

- Dry run on a throwaway tag (e.g. `v0.0.0-ci-test`): gate runs, packages build,
  release created as pre-release, image pushed with the test tag only; verify assets
  download and the image pulls; then delete the test release, tag, and image tag.
- Negative test: a tag on a commit with a deliberately broken check does not publish
  (gate fails) — verified by inspection of the workflow run, not by pushing a broken
  tag to main.
- `actionlint` (if available) or careful review of the workflow YAML; workflow runs
  are visible in Actions for owner review before any real tag.
