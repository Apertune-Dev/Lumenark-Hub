# M5: Conflict Resolution — Proposal

## Why

M4 shipped field-level conflict **detection**: when a client pushes a change to a
record+field the server changed since the client's cursor, the Hub reports a conflict
and does not store the change — the client keeps it locally. What M4 deliberately left
out is **resolution**: the sync spec requires that on conflict the API ask the Lumenark
user to choose an outcome (overwrite server / stay out of sync / load from server, one
record or all), that every resolution be audit-logged, and that resolutions propagate
as change records. M5 adds the Hub-side contract for those flows. This milestone is
smaller than M4: the detection machinery, change log, cursors, and authorization
all exist; M5 extends the push path, adds one lightweight endpoint, one nullable
column, and audit entries.

## What Changes

### Decided design questions (owner answers, 2026-12-27)

- **OQ-9 — overwrite flow:** a resolution marker on re-push. The client re-pushes the
  conflicting change with `"resolution": "overwrite"`; the Hub stores it despite the
  conflict, audit-logs the outcome, and it propagates as a normal change record.
  "Resolve all" = one marked batch push.
- **OQ-10 — outcome reporting:** a lightweight audit-report endpoint
  `POST /api/v1/projects/{id}/resolutions` for the two outcomes that store no changes
  (`load_from_server`, `stay_out_of_sync`). It writes only the audit entry — no change
  record, nothing to propagate (the server version already propagated; deferred changes
  stay local).
- **OQ-11 — conflict state:** stateless. Conflicts keep being recomputed per push from
  the change log (M4 behavior); both detections (`conflict.detected`) and resolutions
  (`conflict.resolve`) are audit-logged so the owner can review each conflict and its
  chosen resolution. No conflicts table.
- **OQ-12 — resolution records:** a nullable `resolution` column on `project_changes`
  (append-only migration) marks resolution change records (e.g., `'overwrite'`);
  pull/snapshot responses include it so clients can render "resolved by …" UI. The
  audit log keeps full details.
- **OQ-13 — deferred visibility:** "stay out of sync" deferrals stay client-local.
  The deferral is reported once for audit (OQ-10), but no persistent Hub-side flag is
  stored; the conflict re-presents naturally on the client's next push attempt.

Recorded in `docs/requirements.md` §7 as OQ-9…OQ-13.

### Hub-side scope (this repository)

1. **Overwrite resolutions on push** — push change objects gain an optional
   `resolution` field (`"overwrite"`). When present AND a conflict would be detected,
   the Hub stores the change anyway (resolution path) instead of rejecting it, sets
   `project_changes.resolution = 'overwrite'`, and audit-logs `conflict.resolve` with
   the outcome and superseded server info. When the marker is present but no conflict
   exists, the change stores normally (no resolution audit). Detection rejections
   themselves become audit-logged (`conflict.detected`) so the audit log lists every
   conflict, not only resolved ones.
2. **Outcome-report endpoint** — `POST /api/v1/projects/{id}/resolutions` with
   `{record_id, field?, outcome}` where outcome ∈ `load_from_server` |
   `stay_out_of_sync`; members only; writes a `conflict.resolve` audit entry and
   returns 204. No change record is created (nothing to propagate for these outcomes).
3. **Resolution column** — append-only migration adding nullable `resolution TEXT` to
   `project_changes`; db insert/pull/snapshot carry it; push responses and pull
   responses expose it.
4. **Project-scoped audit view** — `GET /api/v1/projects/{id}/audit` (members only)
   listing the project's audit entries (conflict detections and resolutions among them),
   satisfying the spec scenario "an owner reviews the project's audit log".
5. **Audit model** — `conflict.detected` (target = project, details: record_id, field,
   rejected change id, server seq/revision/author) and `conflict.resolve` (target =
   project, details: record_id, field, outcome, resolver display name, superseded
   server info for overwrites).

### Lumenark-side scope (Lumenark repository — excluded here)

The user confirmation dialog itself (one record or all at once), local conflict state
and the "conflicted" flag, applying the server version on "load from server",
re-presentation UX on the next sync, incrementing per-record revisions on overwrite
(the spec assigns revisions to the author's device; the Hub stays opaque), and
batching "resolve all" into one marked push plus outcome reports. The Hub contract in
`design.md` is written so the Lumenark repo can implement against it.

### Spec deltas

None. The sync spec's M5 requirements (User-Confirmed Conflict Resolution, Resolution
Audit, Resolutions Propagate) are mechanism-agnostic and already cover this design;
the mechanism decisions are recorded here and in `requirements.md` §7 (OQ-9…OQ-13).

## Open Points for Owner Review

Recommendations are in `design.md` §9; owner veto or confirmation is requested on:

1. **Project-scoped audit view** — new member-only `GET /projects/{id}/audit`
   (recommended) vs relying on the existing global `GET /api/v1/audit` list.
2. **Detection audit granularity** — every conflicting push attempt is logged
   (recommended) vs deduplicating per (record, field, client).
3. **Report-endpoint trust model** — the Hub does not validate that a reported outcome
   corresponds to a real detected conflict (recommended; audit is attribution, not
   enforcement) vs validating against the log with a client-supplied cursor.
4. **Marker on a non-conflicting change** — stored normally with no resolution audit
   (recommended) vs audited as a resolution anyway.
5. **Slice sizing** — three apply slices proposed in `tasks.md` (recommended).

## Scope (non-goals for M5)

- The confirmation dialog UX and all client-local conflict state (Lumenark repo).
- Persisted conflict state / open-conflict listing endpoints (decided against, OQ-11).
- Hub-side validation of reported outcomes (open point 3; recommended against).
- Changing M4's detection semantics, cursors, or change-log ordering.
- Web-UI features; TLS/packaging (M6); any Lumenark desktop code.
