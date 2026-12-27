# Stream Shutdown & file_requested Audience — Proposal

## Why

Two findings reported by the Lumenark desktop-app agent (their "H10" and "H11"),
checked against release `v0.1.1-alpha1` and verified against the code on
2026-12-27:

1. **H10 — the Hub hangs on shutdown while event streams are open.**
   `crates/lumenark-hub-app/src/main.rs:159` serves the router with axum's
   `with_graceful_shutdown`, which waits for all open responses to finish.
   `GET /api/v1/events` streams never finish on their own
   (`run_event_stream` in `crates/lumenark-hub-api/src/events.rs` loops on
   hints + heartbeat until the client disconnects), so SIGTERM/SIGINT leaves
   the process hanging until it is killed. Container stops and systemd
   restarts hit this whenever a client is connected.
2. **H11 — `file_requested` excludes all of the requester's keys, not just
   the requesting key.** The broadcast
   (`crates/lumenark-hub-api/src/routes.rs`, file-request creation) carries
   only `requester_user_id`, and `handle_event` skips the hint when
   `user_id == requester_user_id`. When the original file sits on another
   computer of the same person (a second key of the same user), that computer
   is never told someone needs the file. The exclusion should be per API key:
   the requesting key's stream stays silent, the same user's other keys are
   notified. All other audience rules (edit role, owner) stay the same.

The desktop client already handles both behaviors; no API version change is
needed (hint payloads are unchanged).

## What Changes

- **MODIFIED `sync` requirements** (delta in `specs/sync/spec.md`):
  - *Server Change Notifications* — the Hub SHALL end every open notification
    stream when a shutdown signal arrives, so graceful shutdown completes and
    the process exits promptly; clients observe the end of the stream. New
    scenario: *Shutdown ends open streams*.
  - *Targeted Event Notifications* — `file_requested` SHALL reach project
    members with `edit` **except the API key that created the request**; the
    requester's other keys (same user) SHALL be notified. Scenario *File
    requested* reworded accordingly.
- **Code** (design §2, §3):
  - H11: `EventHint::FileRequested` carries `requester_key_id` instead of
    `requester_user_id`; the broadcast site passes the requesting key id
    (already in scope); `handle_event` excludes only that key.
  - H10: `AppState` gains a shutdown signal (a `tokio::sync::watch` sender —
    pure tokio, no new dependency); `main.rs` sends it from the existing
    signal handler before graceful draining; `run_event_stream` selects on it
    and ends the stream.
- **Docs**: `docs/api.md` audience wording for `file_requested` (H11) and a
  note that streams end on shutdown (H10); `docs/deployment.md` graceful-stop
  note (H10).
- **Tests** (design §4): key A creates a request → key B's stream gets
  `file_requested`, key A's does not; with a stream open, shutdown ends the
  stream task and an HTTP-level graceful shutdown completes within seconds
  while the client sees end-of-stream.

## Non-goals

- No API version change; no hint payload changes; no new event types
  (open point 2 proposes plain stream end, not a `shutdown` event).
- No change to conflict detection/resolution (ADR-006) or to any other
  audience rule — `file_ready`, `membership`, `feedback` keep their current
  audiences (open point 1 discusses `file_ready`).
- No new dependencies (the shutdown signal uses `tokio::sync::watch`).
- No change to pull-based sync: hints remain best-effort accelerations.

## Open points (owner decisions, recommendations in parentheses)

1. **`file_ready` audience.** The agent asked to change only `file_requested`
   ("other audience rules stay the same"), so `file_ready` currently still
   reaches *all* keys of the requester's user. Note: file download is
   requester-key-only, so a `file_ready` hint on the user's other keys is not
   actionable there. Keep as-is per the agent's instruction (recommended for
   this change), or also scope `file_ready` to the requesting key now
   (deviates from the agent's literal words; would need their confirmation)?
   **(Recommendation: keep as-is; pass the observation back to the desktop
   agent.)**
2. **Shutdown signal shape on the stream.** Plain end of stream — the client
   sees EOF and reconnects later (recommended; matches the request and
   "client already handles it") — or an explicit final `event: shutdown`
   hint before ending (additive API surface the client would need to handle)?
   **(Recommendation: plain end.)**
3. **Roadmap milestone number.** M1–M10 are complete and archived; this change
   would be **M11** (recommended), matching how H9 became M10.
4. **Slice plan.** Proposed: slice 1 = H11 (audience + docs/api.md), slice 2 =
   H10 (shutdown + docs), slice 3 = finale (merge delta, archive, roadmap) —
   each an independently green PR (recommended; independent revert) — or
   combine slices 1+2 into a single implementation PR to reduce merge burden?
