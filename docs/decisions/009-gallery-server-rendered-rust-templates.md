# ADR-009: Gallery is server-rendered HTML from Rust templates

- **Status:** Proposed (becomes Accepted when the M2 change is approved)
- **Deciders:** Project owner
- **Date:** 2026-12-27
- **Supersedes:** none; refines the deferred decision in
  [003](003-rust-backend-with-web-frontend.md) (answers OQ-2)

## Context

ADR-003 fixed the backend language (Rust) but explicitly deferred the gallery frontend
framework — server-rendered Rust templates vs. a TypeScript SPA — and required its own
ADR before milestone M2. The gallery must be accessible (keyboard operable, text
alternatives, contrast), work on slow connections, and fit the Apache-2.0-only
dependency policy and the self-hosted single-binary deployment (ADR-004).

## Decision

- The gallery SHALL be **server-rendered HTML** produced by the Rust backend using a
  Rust template engine. The candidate engines are **maud** and **askama**; the final
  pick is an implementation-time decision that requires a license review entry in
  `docs/dependencies.md` per `docs/licensing.md` before use.
- **No TypeScript SPA and no node toolchain** are introduced. Interactive behaviour
  (lazy loading, form submission) uses native HTML capabilities (`loading="lazy"`,
  plain forms, pagination links) plus small amounts of vanilla JavaScript where
  strictly needed, served by the same binary.
- Templates SHALL auto-escape interpolated values by default (XSS prevention); this
  property must be verified for the chosen engine during implementation.

## Consequences

- The Hub stays a single Rust binary with no JavaScript build step; deployment and
  packaging (M6) remain simple.
- Accessibility is addressed in the markup itself (semantic HTML, alt text, focus
  styles), which server rendering controls directly.
- A SPA remains possible later, but would require a new ADR replacing this one.
- OQ-2 is answered by this ADR once the M2 change is approved.
