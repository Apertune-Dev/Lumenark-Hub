# Proposal: M2 — Web gallery

- **Status:** Proposed (awaiting owner review)
- **Date:** 2026-12-27
- **Specs implemented:** `web-gallery`, `sharing` (read side + guest contributions) — **no spec deltas** (see below)
- **Design:** [design.md](design.md) · **Tasks:** [tasks.md](tasks.md)
- **Draft ADRs decided by this change:** [ADR-009](../../../docs/decisions/009-gallery-server-rendered-rust-templates.md) (OQ-2: server-rendered Rust templates) · [ADR-010](../../../docs/decisions/010-rendition-storage-local-filesystem.md) (OQ-3: filesystem rendition storage)

## Summary

Second implementation increment: an owner can upload web-sized renditions from the
Lumenark app, create a share link with a permission tier and UTC expiration, and
guests can browse the gallery in a browser — grid and detail views — and contribute
comments, ratings, and color tags according to the tier. Originals never leave the
desktop app; the Hub stores and serves web-sized renditions only.

## Why this increment second

M1 delivered identity, signed-request auth, and a running server. M2 is the first
user-visible value: the web gallery. It is proposed immediately after M1 so the
owner can review the M2/M3 boundary (open point 1) while the M1 stack merges.

## Scope

**In:**

- Minimal collection/photo data model and append-only migration ([design §2](design.md))
- Rendition upload API (signed, ed25519-v1 from M1) with validation, stored on the
  local filesystem behind a `RenditionStore` trait ([ADR-010](../../../docs/decisions/010-rendition-storage-local-filesystem.md), [design §3](design.md))
- Share backend: create/list/revoke via signed API; share links with hashed tokens,
  permission tiers (`read`, `comment`, `comment+rate`), UTC expiration ([design §4](design.md))
- Server-rendered gallery: grid view with pagination/lazy loading (≥1,000 photos),
  detail view with metadata and comment thread ([ADR-009](../../../docs/decisions/009-gallery-server-rendered-rust-templates.md), [design §5](design.md))
- Guest contributions with display-name prompt: comments, ratings, color tags, with
  **server-side tier enforcement** on every interaction ([design §6](design.md))
- Owner-controlled metadata visibility per share; GPS/location stripped by default
- Accessibility: keyboard operable, text alternatives, contrast ([design §7](design.md))
- Rendition caching (immutable cache headers + ETag) and rate limits on public routes

**Out (M3+):** the Share dialog in the Lumenark desktop app (a Lumenark-side change),
guest contribution lifecycle (edit/delete/moderation), guest feedback sync to the
owner's catalog, notifications (OQ-7), guest downloads and watermarking (OQ-6 —
proposed default: view-only in M2, see open point 4), original-file sync (OQ-1, M4).

## Spec deltas

None. This change implements existing requirements in
[`web-gallery`](../../specs/web-gallery/spec.md) and [`sharing`](../../specs/sharing/spec.md)
without modifying them. The M2/M3 split is task ordering across milestones, not a
spec change; both specs remain the binding statement of required behavior.

## Open points for the reviewer

1. **M2/M3 boundary (main decision).** This proposal makes M2 a vertical slice:
   share management API + guest contributions are included so the gallery is
   demo-able end-to-end (owner uploads → shares → guest views and comments). M3
   would then cover the Lumenark desktop Share dialog, contribution lifecycle
   (edit/delete/moderation), and feedback sync to the owner's catalog. The
   alternative is a read-only M2 (gallery only) with all contributions in M3.
   **Confirm the vertical slice, or request the read-only split.**
2. **OQ-2 → draft ADR-009.** Server-rendered Rust templates (candidates: maud,
   askama; final pick + license review at implementation time). A TypeScript SPA is
   rejected for now: no node toolchain, single-binary deployment, Apache-2.0 policy.
3. **OQ-3 → draft ADR-010.** Local filesystem behind a `RenditionStore` trait; S3-
   compatible storage as a later trait implementation. Renditions are rendered by
   the Lumenark app and uploaded; the Hub validates but does not transcode in M2.
4. **OQ-6 proposed default.** View-only gallery in M2: no download endpoint, no
   watermarking. Revisit in M3 with owner requirements.
5. **Dependency licenses.** Any new crate (template engine, optional `image` crate
   for dimension validation) requires a license-review entry in
   [`docs/dependencies.md`](../../../docs/dependencies.md) per
   [licensing rules](../../../docs/licensing.md) before its implementation task may
   be checked off — same rule as M1.
