# Push Serialization & Stream Connections — Design

Findings verified against the code on 2026-12-27 (file:line references are to
`main` at that date). Sections 1–4 cover the push-serialization finding (the
desktop agent's "H9"); sections 5–6 cover the event-stream connection finding.

## 1. Finding: seq assigned at insert, commits can reorder

`project_changes.seq` is `BIGSERIAL PRIMARY KEY`
(`crates/lumenark-hub-db/migrations/20261227000106_m4_collaboration.sql:48`).
`db::insert_project_change` inserts and returns `seq`
(`crates/lumenark-hub-db/src/lib.rs:1772`). Sequence values are allocated at
INSERT time and are **not** transactional.

Mechanism of the bug: push A inserts (seq 5, uncommitted); push B inserts
(seq 6) and commits first. A pull between the two commits sees seq 6 but not
seq 5 (read-committed visibility). The client stores cursor 6; when A commits,
pulling `since=6` never returns seq 5. The accepted change is permanently
invisible to that client.

Gaps are fine (a rolled-back transaction leaves a hole; pulls use
`seq > cursor`), but **out-of-order commits are not** — they make an accepted
change unreachable.

## 2. Finding: conflict check outside the transaction

`push_changes` (`crates/lumenark-hub-api/src/routes.rs:2044`) currently:

1. acquires a connection, authorizes, reads role and display name;
2. runs `plan_push_change` for every change **on the bare connection**
   (routes.rs:2073-2090) — this is where conflict detection reads server state;
3. only then `conn.begin()` and inserts the accepted changes in one transaction
   (routes.rs:2093).

Two simultaneous pushes of the same record+field both execute step 2 against
the same pre-push state, both plan `Accept`, and both insert. The later seq
wins in pulls; no conflict is ever recorded. The M5 conflict contract
(ADR-006) is thereby not honored under concurrency.

## 3. Fix: serialize on the project row

Transaction shape for `push_changes` (open point 1: row lock vs advisory lock;
row lock recommended):

```rust
let mut tx = conn.begin().await?;
// Lock first, before any planning or insert. Serializes all change-log
// writers of this project; also serializes against delete_project, whose
// UPDATE projects takes the same row lock.
db::lock_project_row(&mut tx, project_id).await?;   // SELECT … FOR UPDATE
// Authorization (membership, role) was read before the transaction; see §7.
let mut plans = ...;                                 // plan_push_change on &mut tx
for plan in plans { /* insert on &mut tx, as today */ }
tx.commit().await?;
```

- `db::lock_project_row`: `SELECT id FROM projects WHERE id = $1 FOR UPDATE`.
  The row must exist (authorization already established that); a missing row
  maps to the existing not-found answer.
- **Lock ordering rule:** the project row is always the first lock taken in any
  transaction that touches a project's change log or membership, so transactions
  cannot deadlock against each other.
- `delete_project` (routes.rs:1363) takes the same lock as its first statement
  (its `UPDATE projects` would take it anyway; making it explicit keeps the
  ordering rule visible and covers the tombstone insert).
- These are the only three production writers to `project_changes`
  (routes.rs:1393, 2100, 2107), so the lock covers every writer.

Why this fixes finding 1: with all writers serialized on the row lock, insert
order equals lock-acquisition order equals commit order — a transaction holding
the lock cannot commit before the transaction that holds it, so seq values
always commit in assignment order. `BIGSERIAL` stays (open point: per-project
counters rejected, proposal non-goals).

Why this fixes finding 2: planning now runs inside the locked transaction, so
the second push's conflict check necessarily observes the first push's
committed rows.

Cost: pushes to the same project serialize. Pushes to *different* projects do
not interact (different rows). For the Hub's scale (a handful of collaborators
per project) this is the correct trade.

## 4. What does not change

- Pull/snapshot read paths: read-only, no lock needed; read-committed visibility
  plus serialized commits gives gap-free cursor advancement.
- The post-commit cursor read and the events hint publish in `push_changes`
  stay after `tx.commit()`.
- Idempotent-retry dedup (`ON CONFLICT (id) DO NOTHING`) is unchanged; under the
  lock the "lost insert race" branch becomes unreachable in practice but stays
  as defense.
- ADR-006 conflict semantics: unchanged — this change makes the existing
  detection hold under concurrency, it does not redefine conflicts.

## 5. Finding: event streams hold pool connections for their lifetime

`run_event_stream` (`crates/lumenark-hub-api/src/events.rs:327`) acquires a
connection at stream start and holds it in a variable for the entire stream
lifetime — every hint and every heartbeat refresh reuses that one connection.
The pool is `PgPoolOptions::new().max_connections(5)`
(`crates/lumenark-hub-db/src/lib.rs:15-20`).

Consequence: ~5 concurrently open streams (the per-key cap is 4,
`HUB_MAX_EVENT_STREAMS_PER_KEY`) exhaust the pool; every other database request
— authentication, pulls, pushes, gallery — then blocks until a stream closes.
Two connected clients can deny service to the whole Hub. Long-lived idle
streams make this worse: the connections are held indefinitely, not just during
active hints.

## 6. Fix: acquire/release around each database touch

`run_event_stream` keeps **no** connection across loop iterations:

- On-connect heads: acquire, run the queries, release (one short-lived
  acquisition for the whole connect burst).
- Each broadcast hint: acquire, run that hint's audience queries
  (`handle_event`), release.
- Each heartbeat tick: acquire, run `refresh_membership`, release.
- `audit_disconnect` already acquires its own connection (events.rs:400) —
  unchanged.

Cost: a pool checkout per hint/heartbeat. Checkout of an idle connection is
microseconds; hints are human-scale events and heartbeats are 20 s apart, so
the added latency is negligible. Under load the acquire simply waits for a free
connection — the same backpressure any request feels, but now streams compete
fairly instead of pinning connections forever.

Alternatives considered (open point 3):
- **Dedicated stream pool** (separate `PgPool` with its own small max): still
  exhaustible by enough streams, adds configuration, and splits capacity that
  could serve requests. Rejected.
- **Holding the connection but raising the pool max**: treats the symptom; any
  finite pool can be pinned by enough streams. Rejected.

The per-key stream cap (4) and heartbeat interval stay unchanged. Pool size
stays `max_connections(5)` (open point 4 — separate tuning concern).

## 7. Authorization races (open point 2)

Membership and role are read before the transaction (authorization happens
before any per-change work, preserving the no-existence-leak answer order). A
role downgrade or removal that commits while a push holds the lock does not
stop that in-flight push — it completed while still authorized. Two options:

- **Change-log writers only** (the reported finding): the window above remains,
  bounded by one push duration.
- **Also lock authorization writers** (recommended): `update_collaborator_role`,
  `remove_project_collaborator`, `leave_project`, and the join/redeem paths take
  the project row lock before writing `project_collaborators`, so
  authorization changes serialize with pushes: a push either completes before
  the change or fails after it. Small extra code; one lock ordering rule
  (project row first) covers all of it.

## 8. Testing strategy (apply phase)

Slice 1 (push serialization):

- **Simultaneous same-field pushes:** two clients push the same record+field
  concurrently (barrier-synchronized); assert exactly one `accepted` and one
  `conflict` (order-independent), and that the conflict names the winner's seq.
- **Pull during parallel pushes:** N concurrent pushes of distinct changes while
  a puller repeatedly pulls `since=cursor`; assert the puller receives every
  accepted change exactly once with no cursor gaps (collect seqs, compare
  against the accepted set).
- **Deletion vs push:** a deletion and a push overlap; assert both complete and
  the tombstone is ordered consistently (pull shows a coherent log).
- Existing push/conflict/idempotency suites keep passing unchanged.

Slice 2 (stream connections):

- **Streams do not exhaust the pool:** open more streams than
  `max_connections` (across multiple keys to respect the per-key cap), then
  assert a normal authenticated request completes within a timeout (before the
  fix this blocks), and that hints still reach every open stream.
- Existing change-notification and slice-5 audience tests keep passing.
