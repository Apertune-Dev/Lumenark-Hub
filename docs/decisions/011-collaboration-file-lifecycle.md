# ADR-011: Collaboration file lifecycle — TTL caches, edit cleanup on delete notices, Hub store-and-forward file requests

- **Status:** Partially superseded — points 1 and 3 are replaced by
  [ADR-013](013-no-automatic-file-deletion.md) (no automatic deletion,
  opt-in `propagate_file_deletion`, `membership_ended` signal); points 2
  (share expiration scope), 4 (Hub store-and-forward file requests), and 5
  (OQ-1 stays open) remain in force.
- **Deciders:** Project owner
- **Date:** 2026-12-27

## Context

The owner refined the collaboration (M4, planned) file model on 2026-12-27:

- Photo deletion on one machine must not delete files on other machines.
- Image deletion should be expiration-based: after an expiration date, photos are deleted.
- In cooperation, machines keep photo files for 1 day by default, but edits are deleted
  when a machine receives information that the picture was deleted.
- A machine must be able to ask for a file from another computer through the server when
  it needs one.

These refine the draft collaboration spec and interact with OQ-1 (bulk original-file sync
between collaborators, still open). The sharing specs (M2/M3, shipped) are explicitly out
of scope: share expiration keeps its current meaning (access denial, extendable, files
kept).

## Decision

1. **Deletion notices propagate; remote file deletion does not.** When a machine learns
   that a photo was deleted, it deletes its local **edits and metadata** for that photo
   (resetting it to the pristine original) but keeps the photo in its project and keeps
   the file until its cache TTL expires. No machine ever deletes another machine's files
   by command.
2. **Expiration-based deletion applies to collaboration files only.** Shares are
   unchanged: at share expiration access is denied (410), the owner can extend the
   expiration to restore access, and Hub-held renditions are not deleted.
3. **Collaboration file cache TTL.** Files received for collaboration are kept locally
   for a TTL, default **1 day**. At TTL expiry the local file is deleted; it remains
   re-fetchable on demand from a machine that still holds it.
4. **On-demand file requests are Hub store-and-forward.** The requesting machine asks the
   Hub; the Hub fetches the file from a machine that holds it (when that machine is
   online) and delivers it to the requester. File bytes transit the Hub.
5. **OQ-1 stays open.** On-demand fetch is an additional mechanism, not a replacement for
   the bulk original-file sync question, which remains to be answered for M4.

## Consequences

- The collaboration spec is updated: the photo-deletion requirement is rewritten, and
  requirements for the collaboration file cache TTL and on-demand file requests are
  added. The sharing spec is unchanged.
- M3 slice 4 (Hub-side photo removal from live shares) is unaffected — it manages the
  share gallery view, not machine-to-machine file lifecycle.
- The M4 proposal must still answer: file-request authorization (presumed project
  membership), TTL configurability, behavior when no machine holding a file is online,
  and what happens to a project entry after its file's TTL expiry. Tracked as OQ-8.
- Hub storage and bandwidth planning must account for store-and-forward file transit.
