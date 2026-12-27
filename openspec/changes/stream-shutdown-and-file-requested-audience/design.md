# Stream Shutdown & file_requested Audience — Design

Code references verified against `v0.1.1-alpha1` (main @ 42825ad) on
2026-12-27. Both fixes live in `crates/lumenark-hub-api/src/events.rs` plus
small wiring in `routes.rs`, `lib.rs`, and `main.rs`.

## §1 Current state (verified)

- `main.rs:159`: `axum::serve(...).with_graceful_shutdown(shutdown_signal())`.
  Axum's graceful shutdown stops accepting new connections and waits for all
  open responses; `shutdown_signal()` (main.rs:34) returns on SIGINT/SIGTERM.
- `events.rs` `run_event_stream` (line 378): `loop { select! { hint =
  hints.recv() => ..., _ = heartbeat.tick() => ... } }`. The only exits are a
  failed `tx.send` (client gone), broadcast closed, or membership-refresh
  failure. An idle connected client therefore keeps the response open
  forever, and graceful shutdown never completes (H10).
- `routes.rs` file-request creation (~line 2377): broadcasts
  `EventHint::FileRequested { project_id, request_id, requester_user_id:
  key.user_id }`. The requesting `key_id` is in scope (`Extension(key_id)`)
  and is already stored on the row (`requested_by_key_id`).
- `events.rs` `handle_event`: `if user_id == requester_user_id { return true;
  }` — excludes every key of the requesting user (H11).
  `can_receive_file_requested` (edit role / owner) is unaffected by H11.

## §2 H11 — per-key `file_requested` exclusion

1. `EventHint::FileRequested` variant: replace field `requester_user_id:
   Uuid` with `requester_key_id: Uuid`. (The `FileReady` variant keeps its
   `requester_user_id` — open point 1.)
2. Broadcast site (file-request creation): pass `requester_key_id: key_id`.
3. `handle_event`: the exclusion becomes `if key_id == requester_key_id {
   return true; }` — the stream's own key id vs the requesting key id. The
   role/owner check (`can_receive_file_requested`) is unchanged and still
   runs for every other key, including the requester's other keys.
4. Update the doc comments on the variant, `handle_event`, and
   `can_receive_file_requested` ("The requester's own user is excluded by the
   caller" → per-key wording).
5. `docs/api.md`: change-notifications audience wording — "except the
   requester's own user" → "except the API key that created the request; the
   requester's other keys (same user) ARE notified"; same for the M4
   file-requests section line (~356).

No payload change: the hint still carries only `{"project_id","request_id"}`.

## §3 H10 — end event streams on shutdown

Mechanism: a `tokio::sync::watch` channel (pure tokio; no new dependency, so
no licensing-review entry needed).

1. `AppState` (api `lib.rs`) gains a field `shutdown: tokio::sync::watch::Sender<bool>`.
   Holding the **sender** in state (not just a receiver) keeps the channel
   alive for the process lifetime, so a stream's `changed()` only ever fires
   on a real shutdown send — never spuriously on sender drop (a receiver-only
   design would break every test stream whose sender was dropped).
2. `AppState::new` gains the corresponding parameter; all constructors
   update — `main.rs` and every test that builds a state (tests pass a fresh
   `watch::channel(false).0` and never send, or a shared helper in
   `tests/common` if one exists).
3. `main.rs`: after building the state, clone the sender into
   `shutdown_signal()`; on SIGINT/SIGTERM it does `let _ = tx.send(true);`
   **before** returning, so streams end while axum drains the remaining
   in-flight (non-stream) requests.
4. `run_event_stream`: at task start, `let mut shutdown =
   state.shutdown.subscribe();`; add a select! arm
   `_ = shutdown.changed() => break`. On break the task drops `tx`, the SSE
   body stream ends, the client sees end-of-stream, and axum's graceful
   shutdown completes. A `changed()` error (sender gone) cannot occur while
   the task holds `state`; if it ever did, treat it as shutdown (break) —
   fail-safe toward exiting.
5. No new streams after shutdown starts: axum stops accepting connections
   when graceful shutdown begins, so `events_handler` cannot be entered anew.
6. `audit_disconnect` on the shutdown path is unchanged (the pool is still
   alive until the process exits).

Why not alternatives: a `broadcast` channel works equally but `watch` maps
one-to-one onto "shutdown happened" state; `tokio-util`'s `CancellationToken`
would add a dependency. A timeout around graceful shutdown would kill
in-flight requests instead of ending streams cleanly — rejected.

## §4 Tests

H11 (extends `change_notifications.rs` / `dcs_slice5.rs` audience suites):
- A user with two keys (A, B), both edit members of a project: key A creates
  a file request → key B's stream receives `file_requested`, key A's stream
  does not (within the existing WAIT bound).
- Role rules unchanged: a view-role member's stream still gets nothing; the
  owner's stream still gets it.
- Regression check per repo convention: stash the fix, run the new test,
  expect FAIL (pre-fix code excludes by user), restore.

H10:
- Stream-level (pattern of `stream_connections.rs`): spawn `run_event_stream`
  for a key, send `true` on the state's shutdown sender, assert the task
  finishes and the message channel closes within the WAIT bound.
- HTTP-level: serve the router on an ephemeral port with
  `with_graceful_shutdown` triggered by the same sender; open a real SSE
  connection (same client approach as `change_notifications.rs`); trigger
  shutdown; assert the serve future completes within a few seconds and the
  client observes end-of-stream.
- Manual smoke (documented in tasks, like M6 slice 4's live verification):
  run the binary, connect a client to `/api/v1/events`, SIGTERM, observe
  exit within seconds and the client seeing the stream end.
- Regression check: stash the fix, run the new tests, expect FAIL/timeout
  pre-fix, restore.

## §5 Docs

- `docs/api.md` — H11 audience wording ( §2.5) and H10: a sentence in the
  change-notifications section that streams end when the Hub shuts down.
- `docs/deployment.md` — the "Stops are graceful (SIGTERM drains in-flight
  requests)" notes gain "open event streams are ended first".
