# Stream Shutdown & file_requested Audience — Tasks

Apply phase plan. Convention: each slice is an independently green PR (all
five checks), PRs base `main`, merged in order. No implementation before this
change is approved and merged (ADR-002). Slice plan per open point 4
(proposed: three slices; combinable per owner decision).

## Slice 1 — H11: per-key `file_requested` exclusion (design §2)

- [ ] `EventHint::FileRequested` carries `requester_key_id`; broadcast site
      passes the requesting `key_id`; `handle_event` excludes only that key;
      doc comments updated
- [ ] `docs/api.md` audience wording updated (change-notifications section
      and the M4 file-requests note)
- [ ] Tests: key A creates a request → key B (same user) gets `file_requested`,
      key A does not; view-role member still gets nothing; owner still gets it
- [ ] Regression check: stash fix → new test FAILS pre-fix → restore
- [ ] All five checks green

## Slice 2 — H10: end event streams on shutdown (design §3)

- [ ] `AppState` gains the shutdown watch sender; `AppState::new` parameter;
      all constructors (main + tests) updated
- [ ] `main.rs` sends the shutdown signal from `shutdown_signal()` before
      returning; `run_event_stream` selects on it and ends the stream
- [ ] `docs/api.md` change-notifications note + `docs/deployment.md`
      graceful-stop note
- [ ] Tests: stream-level (task ends, channel closes, within WAIT) and
      HTTP-level (graceful serve completes within seconds, client sees
      end-of-stream)
- [ ] Regression check: stash fix → new tests FAIL/timeout pre-fix → restore
- [ ] Manual smoke: real binary + connected SSE client + SIGTERM → exits
      within seconds, client sees stream end (record result in the PR)
- [ ] All five checks green

## Slice 3 — Finale

- [ ] Merge the delta (`specs/sync/spec.md`) into `openspec/specs/sync/spec.md`
- [ ] Archive the change
      (`git mv openspec/changes/stream-shutdown-and-file-requested-audience openspec/changes/archive/<date>-stream-shutdown-and-file-requested-audience/`)
- [ ] Roadmap row per open point 3 (proposed M11)
- [ ] Reply to the Lumenark desktop agent with the shipped behaviors (and the
      open point 1 observation about `file_ready`, if the owner chose to pass
      it along)
- [ ] All five checks green
