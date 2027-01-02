# Licenses and Notices

Lumenark Hub uses the **Apache License 2.0** — the same license as
[Lumenark](https://github.com/Apertune-Dev/Lumenark) — so that code, specs, and ideas can
be shared freely between the two projects. Read this before you add or update a
dependency, bundle an asset, change the packaging, or release.

## Rules

- **Review two things separately** for every dependency and bundled asset: whether works
  made with it can be used and sold commercially, and whether the software itself can be
  redistributed. Record the authoritative source, license, attribution, and obligations in
  `docs/dependencies.md` (crates in the Approved table, deployment-stack images in the
  Bundled assets table, which `scripts/check_docs.py` validates against the stack files).
- **Keep all upstream notices:** NOTICE, patent, copyright, font, and other attributions.
  Apache-2.0 does not make them optional. Check each component instead of assuming that it
  needs none.
- **Regenerate `NOTICE`** after changing dependencies, features, release targets, bundled
  assets, or inputs of the generator. Review the result and include it in the change. Never
  edit it by hand: run `python3 scripts/generate_notice.py` (inputs: `docs/dependencies.md`,
  `Cargo.toml`, `Cargo.lock`); `python3 scripts/generate_notice.py --check` and
  `scripts/check_docs.py` fail on drift.
- **Never leave out a component silently.** Missing or unclear license information needs a
  reviewed clarification.
- **A person reviews** code that is embedded while building, native libraries, and licenses
  with obligations about source, share-alike, fonts, patents, or data. Automation does not
  replace this.
- **Prefer pure Rust with a license that fits Apache-2.0** (MIT, BSD, Apache-2.0, ISC,
  MPL-2.0 with review, Unicode-3.0 for data). Copyleft licenses (GPL, AGPL, SSPL) are not
  accepted for Hub dependencies.
- **Shareable project rules:** the documentation conventions of this repository — OpenSpec
  specs (`### Requirement:` / `#### Scenario:` format, propose → apply → archive workflow),
  binding ADRs in `docs/decisions/`, and status recorded only in `docs/roadmap.md` — are
  part of the project's public contract and should stay consistent with Lumenark's
  conventions so the two projects remain easy to navigate side by side.

## Contribution license grant

Contributions to Lumenark Hub are accepted under Apache-2.0, matching the project license.
By submitting a pull request, the contributor grants the project the rights described in
Apache-2.0 section 5 (contribution licensing) — the same model Lumenark uses. A formal
CLA is not required; the pull request itself is the grant.

## Before a release

1. Dependency license review recorded in `docs/dependencies.md`.
2. `NOTICE` regenerated (`python3 scripts/generate_notice.py`), reviewed, and packaged
   with every distribution (container image, packages).
3. License and attribution texts included in the podman image and installers.
