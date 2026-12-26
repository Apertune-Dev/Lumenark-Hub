# Contributing to Lumenark Hub

Thank you for helping improve Lumenark Hub. We welcome testers, coders,
documentation writers, designers, and community support volunteers. You do not
need to write Rust code to make a useful contribution.

> **Current stage: planning.** The repository contains documentation and
> requirements only. The most useful contributions right now are reviews of the
> [requirements](../docs/requirements.md), the
> [OpenSpec specifications](../openspec/specs/), and the
> [architecture decisions](../docs/decisions/README.md) — plus answering the
> [open decisions](../docs/roadmap.md#open-decisions).

## Ways to contribute

### Review documentation and specifications

- Read [the requirements](../docs/requirements.md), the
  [specifications](../openspec/specs/), and the
  [ADRs](../docs/decisions/README.md), and report gaps, contradictions, or
  unclear scenarios with the [bug report template](https://github.com/Apertune-Dev/Lumenark-Hub/issues/new?template=bug_report.md).
- Check that the specs cover your real-world sharing and collaboration
  workflows; propose missing scenarios.
- Small, focused corrections can go directly to a documentation pull request.

### Test the application

- Once implementation milestones land (see [the roadmap](../docs/roadmap.md)),
  build and run the Hub, and help cover Linux, macOS, and Windows, different
  browsers, PostgreSQL versions, and podman vs. bare-metal installs.
- Report reproducible problems with the
  [bug report template](https://github.com/Apertune-Dev/Lumenark-Hub/issues/new?template=bug_report.md).
  Include your OS, Hub version or commit, installation method, exact steps,
  expected and actual behavior, and relevant logs.
- Use copies of photos and catalogs for data-safety testing. Never use your
  only copy of irreplaceable files for a potentially destructive test.

### Write code and tests

- Pick an unassigned issue, or discuss a larger idea before starting work.
- Read [the architecture](../docs/architecture.md), the
  [architectural decisions](../docs/decisions/README.md), and the
  [repository conventions](../AGENTS.md).
- Follow the spec-driven workflow for features: an approved specification or
  active [OpenSpec](https://openspec.dev) change is required before implementation.
- Create a dedicated branch from an up-to-date `main`, keep the change focused,
  and add or update tests for behavior you change.
- Open a pull request that explains what changed, why, and how you verified it.

### Create and improve documentation

- Correct inaccurate or outdated material, clarify installation and usage,
  write tutorials, improve examples, or suggest better issue and PR guidance.
- Open an issue describing the page and suggested improvement, or submit a
  documentation pull request directly.
- Documentation, examples, and templates are contributions too; the license
  grant below applies to them.

### Support other users and help with triage

- Answer questions in Discussions Q&A and link to relevant documentation when
  possible.
- Reproduce bug reports, add missing environment details, identify duplicates,
  and help keep issue discussions constructive.
- Welcome newcomers, but do not promise that a feature or fix will be accepted
  or scheduled. Direction and priority questions belong to the maintainers.

### Contribute design and UX ideas

- Propose workflow and interface improvements in Discussions → Ideas.
- Explain the user problem and workflow, not only the desired visual treatment.

## Create issues and join discussions

Before posting, search existing issues and discussions and check the
[roadmap](../docs/roadmap.md) and [specifications](../openspec/specs/) to avoid
duplicates.

| What you need | Where to go |
|---|---|
| Report incorrect behavior or a data-safety problem | [New bug report](https://github.com/Apertune-Dev/Lumenark-Hub/issues/new?template=bug_report.md) |
| Propose a feature or improvement | [New feature request](https://github.com/Apertune-Dev/Lumenark-Hub/issues/new?template=feature_request.md) |
| Ask for help using Lumenark Hub | Discussions Q&A |
| Discuss a possible feature before writing a formal request | Discussions → Ideas |
| Chat about the project or community | Discussions → General |
| Share a workflow, script, or other thing you made | Discussions → Show and tell |

For feature requests, describe the user problem and workflow first, then the
proposed solution and alternatives. For bugs, include reproduction steps and
environment details rather than only a screenshot.

Do not post API keys, tokens, passwords, private keys, private photographs, or
other personal data. Remove private paths and identifying information from logs.
If a report needs sensitive material, wait for a maintainer to arrange a safe
handoff.

## Project direction and decisions

Lumenark Hub is developed in the open, and maintainer decisions should be
explained and documented. Community discussion is valuable, but the project is
not governed by majority vote.

The **repository owner has final authority** over project direction, roadmap
priorities, specifications, architectural decisions, and whether contributions
are accepted and merged. Maintainers may delegate reviews and day-to-day triage.
Discussions, comments, and polls advise those decisions; they do not override
them. Significant decisions should be recorded in the relevant OpenSpec change,
architectural decision record, or roadmap entry.

## Contribution workflow

1. **Coordinate.** For a feature or significant redesign, discuss it first and
   create or update the required OpenSpec change. Small fixes, tests, and
   documentation corrections can usually go directly to a focused pull request.
2. **Branch.** Create a dedicated `<type>/<description>` branch from an
   up-to-date `main`. Never commit directly to `main`.
3. **Implement.** Follow the existing architecture and ADRs. Never modify or
   transfer original photo files, protect user privacy, and identify any
   third-party material.
4. **Verify.** Run the applicable checks:

   ```bash
   python3 scripts/check_docs.py
   python3 -m unittest discover -s scripts -p 'test_*.py' -v
   ```

   Once implementation starts, the Rust checks (`cargo fmt`, `cargo clippy`,
   `cargo test`) will be added here. If you cannot run a check, say so in the
   pull request rather than claiming it passed.
5. **Submit a pull request.** Link the issue or specification, summarize the
   change, list the checks and hand testing performed, and include screenshots
   for user-interface changes. Update `docs/dependencies.md` and the generated
   `NOTICE` when dependencies or bundled assets require it (see
   [the licensing rules](../docs/licensing.md)).

Maintainers may request changes or decline a contribution. Feedback on the code
or proposal is intended to improve the project, not to judge the contributor.

## Contribution license grant

Lumenark Hub is distributed under the [Apache License, Version 2.0](../LICENSE).

By committing your original material to this repository or offering it through a
pull request, **you agree that your contribution is licensed under Apache-2.0**.
You grant the project and its users the rights to use, reproduce, modify,
distribute, and sublicense that contribution under those terms. This applies to
code, tests, documentation, templates, images, and other original material in the
commit or pull request. No separate CLA signature is required.

You confirm that you own the material or have permission to submit it and grant
these rights. This is a license grant, **not a transfer of copyright ownership**.
Third-party material remains under its original license; identify its source and
license, ensure that you may redistribute it, and follow the project's
[notice rules](../docs/licensing.md).

## Community expectations

Be respectful, constructive, and welcoming. Critique ideas rather than people,
assume good faith, and help keep discussions useful for others. Harassment,
private-data exposure, and deliberately unsafe instructions are not acceptable.
See the [code of conduct](../CODE_OF_CONDUCT.md).
