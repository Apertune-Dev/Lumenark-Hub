# ADR-013: Collaboration file lifecycle — no automatic deletion, opt-in propagation, membership-ended signal

- **Status:** Accepted
- **Deciders:** Project owner
- **Date:** 2026-12-27
- **Replaces:** ADR-011 points 1 and 3 (ADR-011 points 2, 4, and 5 remain in force)

## Context

ADR-011 decided that collaboration files live in TTL caches (default 1 day)
and that photo deletion notices never delete files on other machines. The
owner has since decided otherwise for the Lumenark desktop client:

- Files that members received are **never deleted automatically** on their
  computers. The only exception is a per-project setting, off by default:
  when on, a photo one member deletes is also deleted on the computers of
  the others.
- After access to a project was removed on the server, the client without
  access may delete the files it received — but only on an explicit signal
  from the Hub, never inferred from timeouts or generic errors.

ADR-011's TTL cache (point 3) contradicts the first decision, and its
blanket "no machine ever deletes another machine's files by command"
(point 1) contradicts the opt-in exception. This ADR replaces those two
points; ADR-011's share-expiration scope (point 2), Hub store-and-forward
file requests (point 4), and the open OQ-1 question (point 5) are
unchanged.

## Decision

1. **No automatic file deletion.** Clients keep received collaboration
   files without a time limit. The former per-project `file_cache_ttl_seconds`
   setting is deprecated: the Hub still accepts it in requests, ignores it,
   and always returns `null`. The Hub's own relay copies are unaffected —
   they are still deleted after delivery or after `HUB_FILE_REQUEST_TTL_SECONDS`.
2. **Opt-in deletion propagation.** Each project has a `propagate_file_deletion`
   setting (default `false`, owner-only to change, audit-logged). When the
   Hub accepts a `photo` tombstone, it stamps the stored change with
   `delete_files` set to the setting's value **at that moment**; client-sent
   values are ignored, and the flag is returned in pull and snapshot
   responses. Changing the setting later never alters earlier changes.
   `delete_files` applies only to files a member received from others — a
   member who added a photo keeps their own original (the client enforces
   this). Deleting only the local file, without removing the photo from the
   project, is never sent.
3. **Explicit end-of-access signal.** After access to a project has ended
   (member removed, member left, or project deleted), project requests from
   the former member answer `403` with code `membership_ended` instead of
   `404`. People who were never members still get `404`, so a project's
   existence does not leak; re-invitation restores normal answers. **Only
   this answer** tells a client that access has ended and may then offer
   deleting the files it received; `401`, `404`, timeouts, or missing events
   must never be taken as a reason to delete files. The Hub never requires
   deletion — the client offers it to the user.

## Consequences

- The collaboration spec's "Collaboration File Cache TTL" requirement is
  removed and the photo-deletion requirement rewritten (merged with the
  desktop-client-support change at its finale).
- `project_changes` gains a `delete_files` column and `projects` gains
  `propagate_file_deletion` (append-only migrations).
- Former members are distinguishable from strangers via kept
  ended-membership records (ADR-011's deletion-notice model is replaced by
  the stamped-flag model above).
- Lumenark clients implement: keep received files indefinitely; honor
  `delete_files` only for files received from others; offer file deletion
  only after a `membership_ended` answer.
