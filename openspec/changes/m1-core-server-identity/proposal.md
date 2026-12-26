# Proposal: M1 — Core server & identity

- **Status:** Proposed (awaiting owner review)
- **Date:** 2026-12-26
- **Specs implemented:** `identity`, `platform` — **no spec deltas** (see below)
- **Design:** [design.md](design.md) · **Tasks:** [tasks.md](tasks.md)

## Summary

First implementation increment of Lumenark Hub: a Rust HTTP API server backed by
PostgreSQL that can enroll an owner, pair additional device keys, verify signed
requests, revoke keys, and recover from lost keys. No gallery, sharing, or sync yet.

## Why this increment first

Everything else — web gallery (M2), sharing (M3), collaboration and sync (M4–M5) —
builds on identity and a running server. M1 is the only milestone with **no blocking
open questions** (OQ-1 blocks M4, OQ-2/OQ-3 block M2, OQ-4/OQ-5/OQ-6 block M3; see
[roadmap](../../../docs/roadmap.md)), so it is the correct first increment.

## Scope

**In:**

- Cargo workspace and crate layout ([design §1](design.md))
- PostgreSQL schema and append-only migrations for the identity tables ([design §3](design.md))
- Owner enrollment with a one-time recovery code ([design §5](design.md), [§7](design.md))
- Device pairing with single-use, short-lived pairing codes ([design §6](design.md))
- Signed-request authentication middleware, Ed25519, versioned algorithm ([design §4](design.md))
- Key listing and revocation
- Minimal audit log for identity operations ([design §8](design.md))
- Rate limiting on auth and pairing endpoints ([design §8](design.md))
- Health endpoint, configuration, JSON error format ([design §2](design.md), [§9](design.md))
- Dev tooling to generate test keypairs locally ([design §5](design.md))

**Out (later milestones):** web gallery and renditions (M2), shares (M3),
collaboration and sync (M4–M5), packaging and TLS deployment docs (M6).
Production key generation happens in the Lumenark desktop app — a Lumenark-side
change (roadmap known gaps). **The Hub never generates or sees private keys.**

## Spec deltas

None. This change implements existing requirements in
[`identity`](../../specs/identity/spec.md) and [`platform`](../../specs/platform/spec.md)
without modifying them. The identity spec allows "signed requests or
challenge-response"; this design picks signed requests ([design §4](design.md)) — a
design refinement within the spec, not a spec change.

## Open points for the reviewer

1. **TLS.** M1 binds to `127.0.0.1` by default; TLS termination via reverse proxy is
   documented in M6. Direct non-localhost exposure without TLS remains a documented
   deployment error until then (platform spec, TLS requirement). Confirm this is
   acceptable, or request optional rustls support inside M1.
2. **Dependency licenses.** Every candidate crate in [design §10](design.md) requires
   a license review entry in `docs/dependencies.md` (created by this change) per
   [licensing rules](../../../docs/licensing.md) before its implementation task may be
   checked off.
3. **First-run enrollment race.** While no owner exists, `/enroll` is open to anyone
   who can reach the server (first-come-first-served, rate-limited). Mitigated by the
   localhost default bind and deployment docs telling operators to enroll immediately.
   Confirm acceptable.
