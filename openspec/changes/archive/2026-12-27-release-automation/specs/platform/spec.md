# Platform Spec Delta — Release Automation

Delta for the `platform` domain. On archive, the ADDED requirement merges into
[`openspec/specs/platform/spec.md`](../../../../specs/platform/spec.md).
See the [change proposal](../../proposal.md) and [design](../../design.md).

## ADDED Requirements

### Requirement: Automated Release Publishing

Version tags SHALL trigger a gated release pipeline that publishes distribution
artifacts — GitHub release packages built by the repository's own packaging script and
a container image in the project's registry — only after the project's checks pass on
the tagged commit. Local builds with the same script SHALL remain possible.

#### Scenario: Tag triggers a gated pipeline
- **WHEN** a version tag (`v*`) is pushed
- **THEN** the pipeline SHALL run the project's checks on the tagged commit
- **AND** SHALL NOT publish any artifact unless all checks pass

#### Scenario: Packages from the repo script
- **WHEN** the pipeline builds release packages
- **THEN** they SHALL be produced by `scripts/build-packages.sh` (the same script
  operators can run locally) and attached to the GitHub release for the tag
- **AND** SHALL include the generated `NOTICE` file

#### Scenario: Container image published
- **WHEN** a version tag is published
- **THEN** the container image built from the repository `Containerfile` SHALL be
  pushed to the project's container registry under the version tag
- **AND** full (non-pre-release) releases SHALL also update the `latest` tag

#### Scenario: Pre-release tags
- **WHEN** the tag carries a pre-release identifier (for example `v0.2.0-rc.1`)
- **THEN** the GitHub release SHALL be marked as a pre-release
- **AND** the `latest` image tag SHALL NOT be updated

#### Scenario: Local builds remain possible
- **WHEN** an operator builds release artifacts on their own machine
- **THEN** `scripts/build-packages.sh` SHALL produce the same package layouts without
  any CI-only knowledge
