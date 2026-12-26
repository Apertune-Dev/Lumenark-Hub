# ADR-003: Rust backend with a web frontend

- **Status:** Accepted
- **Deciders:** Project owner
- **Date:** 2026-12-26

## Context

Lumenark is written in Rust (edition 2024) with a strict Apache-2.0 dependency policy. The
Hub needs a server backend (API, sync engine, rendition pipeline) and a browser-based web
gallery for guests.

## Decision

- The **backend is written in Rust**, matching the Lumenark ecosystem: tokio for async,
  Apache-2.0-compatible crates only, and the same dependency review rules
  (`docs/licensing.md`).
- The **web gallery is a browser frontend** served by the Hub. The frontend framework
  (server-rendered Rust templates vs. a TypeScript SPA) is an **open decision** (OQ-2) and
  requires its own ADR before milestone M2 starts.

## Consequences

- Knowledge, tooling, and possibly code (e.g. image decoding, edit-graph types) can be
  shared with Lumenark.
- The frontend framework choice is explicitly deferred; it must not be made silently
  inside an implementation change.
