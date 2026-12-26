# ADR-001: Apache-2.0 license

- **Status:** Accepted
- **Deciders:** Project owner
- **Date:** 2026-12-26

## Context

Lumenark, the desktop application this Hub companions, is licensed Apache-2.0. The Hub
shares data model concepts (catalog entries, comments, ratings, color labels, edit graphs)
and conventions (OpenSpec, ADRs) with Lumenark, and the two projects are meant to be
navigated and reused side by side.

## Decision

Lumenark Hub is licensed under the **Apache License 2.0**, the same license as Lumenark.
Only dependencies whose licenses are compatible with Apache-2.0 redistribution and
commercial use are accepted. The rules in `docs/licensing.md` apply to every dependency,
asset, and release.

## Consequences

- Code, specs, and documentation can be shared between Lumenark and Lumenark Hub without
  license friction.
- Copyleft dependencies (GPL/AGPL/SSPL) are excluded.
- A `NOTICE` file with all upstream attributions must be generated and packaged with every
  distribution.
