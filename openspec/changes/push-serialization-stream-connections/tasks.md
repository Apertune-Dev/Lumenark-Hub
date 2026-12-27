# Push Serialization & Stream Connections — Tasks

Apply phase plan. Convention: each slice is an independently green PR (all five
checks), PRs base `main`, merged in order. No implementation before this change
is approved and merged (ADR-002).

## Slice 1 — Serialized project pushes (design §1–§4)

- [ ] `db::lock_project_row` (`SELECT … FOR UPDATE`); `push_changes` begins the
      transaction, takes the lock first, then plans (conflict check) and inserts
      inside it (design §3)
- [ ] `delete_project` takes the same lock before writing its tombstone
- [ ] Authorization writers take the same lock (open point 2 — only if approved:
      role change, removal, leave, join/redeem)
- [ ] Tests: two simultaneous pushes of the same record+field → exactly one
      accepted and one conflict; a pull during many parallel pushes receives
      every accepted change with no cursor gaps; deletion vs push serialization
- [ ] Existing push/conflict/idempotency suites keep passing; all five checks
      green

## Slice 2 — Event streams do not hold database connections (design §5–§6)

- [ ] `run_event_stream` acquires/releases the pool connection around each
      database touch (on-connect heads, each hint, each heartbeat refresh)
      instead of holding one for the stream lifetime
- [ ] Tests: more open streams than `max_connections` still leave API requests
      responsive (with a timeout) and hints still reach every open stream
- [ ] Existing change-notification and event-audience suites keep passing; all
      five checks green

## Slice 3 — Finale

- [ ] Merge the delta (`specs/sync/spec.md`) into `openspec/specs/sync/spec.md`
- [ ] Archive the change
      (`git mv openspec/changes/push-serialization-stream-connections openspec/changes/archive/<date>-push-serialization-stream-connections/`)
- [ ] Roadmap row per open point 5 (numbering vs the pending M8/M9 finales)
- [ ] All five checks green
