# ADR-002: OpenSpec spec-driven development

- **Status:** Accepted
- **Deciders:** Project owner
- **Date:** 2026-12-26

## Context

Lumenark uses [OpenSpec](https://openspec.dev) for spec-driven development: normative
requirements live in `openspec/specs/`, and work happens through changes that are proposed,
applied, and archived. The same shareable rules keep both projects consistent and make
AI-assisted development predictable.

## Decision

Lumenark Hub adopts the same OpenSpec workflow:

1. Normative requirements live in `openspec/specs/<domain>/spec.md`, using the
   `### Requirement:` / `#### Scenario:` format (4 hashtags for scenarios) with
   **WHEN** / **THEN** statements.
2. Work starts as a change under `openspec/changes/<name>/` with `proposal.md`,
   `design.md`, `tasks.md`, and delta specs.
3. **No implementation code without an approved spec or active change.**
4. Completed changes are archived: deltas merge into `openspec/specs/`, and the change
   moves to `openspec/changes/archive/<date>-<name>/`.
5. Project-level context for tooling and agents lives in `openspec/project.md`.

## Consequences

- The initial specs in `openspec/specs/` (platform, identity, web-gallery, sharing,
  collaboration, sync) are the normative baseline for the first implementation changes.
- Requirements in `docs/requirements.md` are the human-readable companion; the specs are
  normative. If they disagree, the specs win and the requirements document must be updated.
