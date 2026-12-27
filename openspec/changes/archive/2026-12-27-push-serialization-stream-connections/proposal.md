# Push Serialization & Stream Connections — Proposal

## Why

Reported by the Lumenark desktop-app agent (finding "H9" in their Hub review) after
reading the Hub code, and verified against the code on 2026-12-27. Three
correctness/availability bugs in shipped code:

1. **Pushes to one project can commit out of sequence order.** `project_changes.seq`
   is `BIGSERIAL` — the value is assigned at INSERT. Two overlapping pushes can
   commit out of order; a pull in between sees the higher seq only, the client
   advances its cursor past the lower one, and that accepted change is never
   delivered to that client.
2. **The conflict check runs outside the transaction.** `push_changes` plans every
   change (conflict detection) on the bare connection and only then begins the
   transaction for the inserts. Two simultaneous pushes of the same record+field
   both read the same pre-push state and are both accepted — one silently
   supersedes the other with no conflict recorded.
3. **Every open event stream holds a database connection for its entire lifetime**,
   and the pool is `max_connections(5)`. Roughly five open streams exhaust the
   pool and block all API traffic (auth, pulls, pushes); two connected clients
   (per-key stream cap 4) can deny service to the whole Hub.

The desktop client's sync correctness depends on the first two; the third is an
availability bug that a few connected clients can trigger accidentally.

## What Changes

- **New requirement in the `sync` spec** (delta in `specs/sync/spec.md`):
  Serialized Project Pushes — all change-log writers serialize on the project row
  lock; sequence numbers commit in assignment order; project deletion takes the
  same lock.
- **MODIFIED `sync` requirements** (same delta): Conflict Detection — the check
  runs inside the same locked transaction as the insert; Server Change
  Notifications — an open stream does not hold a database connection for its
  lifetime.
- **Code** (design §3, §6): `push_changes` locks the project row first and plans +
  inserts in one transaction; `delete_project` takes the same lock;
  `run_event_stream` acquires/releases the pool connection around each database
  touch instead of holding it for the stream's life.
- **Tests** (design §8): simultaneous same-field pushes → one accepted, one
  conflict; a pull during many parallel pushes receives every change; deletion vs
  push serialization; more open streams than pool connections still leave API
  requests responsive.

## Non-goals

- Changing conflict detection or resolution semantics (ADR-006 unchanged) — this
  change makes the existing detection actually hold under concurrency.
- Replacing `BIGSERIAL` with per-project counters: gaps on rollback are harmless
  (pulls use `seq > cursor`); only out-of-order commits are the bug, and the lock
  removes those.
- Pool size tuning, WebSocket transport, stream cap changes, retry logic for
  pushes.

## Open points (owner review before merge)

1. **Lock mechanism:** project row `SELECT … FOR UPDATE` (recommended — deletion
   already locks the row via its UPDATE, one lock currency, visible in
   `pg_locks`) vs `pg_advisory_xact_lock`.
2. **Lock scope:** change-log writers only (push, deletion — the reported
   finding) vs also authorization writers (role change, removal, leave, join) so
   authorization changes serialize with in-flight pushes (recommended — small
   extra code, closes the role-downgrade-races-push window; design §7).
3. **Stream fix shape:** acquire/release the pool connection around each database
   touch (recommended) vs a dedicated small pool for streams.
4. **Pool size:** leave `max_connections(5)` (recommended — separate tuning
   concern) vs raise it in this change.
5. **Milestone recording:** numbering at finale time — the M8 (release
   automation) and M9 (desktop client support) finales are still pending; confirm
   whether this change records as M10 or as a maintenance row.
