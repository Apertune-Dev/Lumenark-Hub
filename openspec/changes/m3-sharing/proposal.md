# Proposal: M3 — Sharing management & contribution lifecycle

- **Status:** Proposed (awaiting owner review)
- **Date:** 2026-12-27
- **Specs implemented:** `sharing` (remaining Hub-side requirements), `web-gallery` (photo-removal filtering) — **one small spec delta** (OQ-5 decision recorded in the sharing spec)
- **Design:** [design.md](design.md) · **Tasks:** [tasks.md](tasks.md)

## Summary

Third increment, scoped to the remaining Hub-side requirements of the approved
sharing spec (owner confirmed "full spec scope" on 2026-12-27): share management
(change tier, extend expiration, contribution counts), the guest contribution
lifecycle (in-session guest edit/delete + owner moderation with tombstones), and
photo removal so live shares stop serving removed photos. M2 already shipped
share creation, tiers, revocation, and contribution posting.

## Why this increment third

M1 (identity) and M2 (web gallery) are complete and archived. The sharing spec's
remaining Hub-side requirements are the natural next slice. The Lumenark-UI share
dialog is a Lumenark-repo change and feedback sync to the owner's catalog belongs
to the M4 sync engine, so both are explicitly out of scope here.

## Scope

**In:**

- **Share management:** `PATCH /api/v1/shares/{id}` (change tier, extend/change
  expiration), contribution counts in `GET /api/v1/shares` ([design §2](design.md))
- **Guest contribution lifecycle:** browser-session guest credential (cookie) for
  editing/deleting one's own contributions; owner moderation list + hide/unhide
  with tombstones ([design §3](design.md)–[§4](design.md))
- **Photo removal:** `DELETE /api/v1/photos/{id}` (soft remove) so live shares
  stop serving removed photos ([design §5](design.md))
- Append-only migration `20261227000104_m3_lifecycle.sql` ([design §6](design.md))
- **Recorded decisions** (this PR): OQ-4 no share passwords, OQ-5 mandatory
  expiration, OQ-6 Hub view-only with watermarking in the Lumenark app, OQ-7
  notifications deferred — in `docs/requirements.md` §7, the roadmap, and the
  decisions index

**Out:** Share creation from the Lumenark UI (Lumenark-repo change), guest
feedback sync to the owner's catalog (M4 sync engine), share passwords (OQ-4:
no), never-expires shares (OQ-5: mandatory), Hub downloads/watermarking (OQ-6:
view-only, watermarking in the Lumenark app), notifications (OQ-7: deferred),
guest self-service beyond the browser session, display of ratings/color tags in
the guest gallery.

## Spec deltas

One small delta in [`sharing`](../../specs/sharing/spec.md): the Expiration
requirement's parenthetical about open question OQ-5 is replaced with the
recorded decision (mandatory expiration, decided 2026-12-27). All other M3 work
implements existing requirements without modifying them — including the Guest
Contribution Lifecycle requirement, whose in-session guest edit/delete and owner
moderate-delete this change implements.

## Open points for the reviewer

1. **Guest session lifetime.** Proposal: a session cookie (no `Expires` attribute
   — cleared when the browser closes, matching "during their browser session")
   plus a server-side row valid until the share expires. Alternative: a fixed
   window (e.g., 24 h). Confirm or adjust.
2. **Display-name claiming.** Proposal: the first guest to use a display name in
   a share claims it (session bound to share + name); later contributions with
   that name require the matching session cookie, preventing impersonation.
   Two guests wanting the same name: the second picks another. Confirm.
3. **Share PATCH validation.** Proposal: expiration must stay in the future
   (shortening allowed; past dates rejected — revoke exists for instant cutoff).
4. **Photo removal semantics.** Proposal: soft remove (`removed_at` tombstone,
   recoverable, M4 can propagate); rendition files stay on disk until an ops
   cleanup (M6). Hard delete rejected for audit/sync reasons.
5. **Form-post UX.** Proposal: contribution endpoints answer form-encoded posts
   with a `303` redirect back to the detail page (JSON clients keep JSON
   responses), so the no-JavaScript browser flow navigates naturally.
