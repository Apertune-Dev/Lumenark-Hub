# M5: Conflict Resolution — Design

Hub-side technical contract for user-confirmed conflict resolution, extending the M4
push/pull machinery (see the archived M4 design §3). All endpoints are under `/api/v1`
with bearer auth; "member" means the authenticated device key is the project owner's
user or a collaborator (M4 convention: non-members get 404, no existence leak;
authorization before validation).

## 1. Schema (migration `20261227000107_m5_conflict_resolution.sql`, append-only)

```sql
-- Resolution marker on change records (OQ-12). NULL = ordinary change;
-- 'overwrite' = stored via the M5 resolution path (push marker).
ALTER TABLE project_changes ADD COLUMN resolution TEXT;
```

No other tables: conflict state stays stateless (OQ-11) — conflicts are recomputed
from the change log on each push, exactly as M4 does. Audit history lives in the
existing `audit_log` table.

## 2. Overwrite resolutions on push (OQ-9)

`POST /api/v1/projects/{id}/changes` (M4 endpoint) change objects gain one optional
field:

```json
{
  "id": "<uuid>",
  "record_id": "<uuid>",
  "record_type": "metadata_field",
  "field": "caption",
  "revision": 5,
  "client_timestamp": "2026-12-27T12:00:00Z",
  "payload": { "value": "Mine wins" },
  "resolution": "overwrite"
}
```

Processing (extends M4's two-phase push):

1. **Phase 1 (per change, against pre-push state):** validate → dedup → conflict
   check, as in M4. additionally:
   - If a conflict **would** be detected and the change carries
     `"resolution": "overwrite"`, the change is planned as **Accept (resolution)**
     instead of Conflict: it will be stored, with `resolution = 'overwrite'`.
   - If the marker is present but **no** conflict exists, the change plans as a
     normal Accept (stored without the resolution marker; no resolution audit —
     open point 4).
   - If a conflict is detected and there is **no** marker, the change plans as
     Conflict exactly as M4 (not stored) — and phase 2 now also audit-logs the
     detection (see §4).
2. **Phase 2 (one transaction):** accepted changes insert as in M4; resolution
   accepts insert with the `resolution` column set. Per-change results are unchanged
   in shape: a resolution accept reports `"status": "accepted"` with its `seq` (the
   client knows it marked the change; the stored record carries the marker for
   everyone else). Conflict results are unchanged.

Semantics notes:

- The stored resolution change keeps the **client's revision** (the spec assigns
  revisions to the author's device; clients increment on overwrite). The log then
  holds both the server's earlier change and the resolution; clients fold by the
  deterministic ordering (record, revision, timestamp, author key) — folding is
  client-side (Lumenark repo); the Hub stays opaque.
- "Resolve all" is one batch push with the marker on each conflicting change;
  per-change results report each outcome independently.
- A retried resolution push (same change id) dedups as `duplicate`, as in M4.

## 3. Outcome-report endpoint (OQ-10)

`POST /api/v1/projects/{id}/resolutions` — members only.

```json
{ "record_id": "<uuid>", "field": "caption", "outcome": "load_from_server" }
```

- `field` is optional (null = record-level), mirroring change records.
- `outcome` ∈ `"load_from_server"` | `"stay_out_of_sync"` (the two outcomes that
  store no changes). `"overwrite"` is **not** accepted here — overwrites go through
  the push marker so storage and audit stay atomic.
- The Hub writes one `conflict.resolve` audit entry (§4) and returns `204`.
  **No change record is created** — nothing to propagate: the server version already
  propagated (load-from-server), or the local change stays local (stay-out-of-sync,
  OQ-13).
- Validation: `record_id` must be a UUID (serde), `outcome` must be in the enum,
  `field` ≤ 200 chars when present. Authorization (membership) runs before
  validation.
- Trust model (open point 3): the Hub does **not** verify that a conflict actually
  exists for the reported record+field — audit entries are attribution, not
  enforcement. An optional `base_cursor` may be included by clients and is copied
  into the audit details for context.

## 4. Audit model (OQ-11)

Two new audit actions, both with `target = project_id` and a `details` JSON object:

| Action | When | Details |
|---|---|---|
| `conflict.detected` | A push change is rejected as a conflict (M4 path) | `project_id`, `record_id`, `field`, `rejected_change_id`, `server_seq`, `server_revision`, `server_author_key_id`, `reporter_display_name` |
| `conflict.resolve` | An overwrite resolution is stored (push marker), or an outcome is reported (§3) | `project_id`, `record_id`, `field`, `outcome` (`overwrite` / `load_from_server` / `stay_out_of_sync`), `resolver_key_id`, `resolver_display_name`, plus `resolved_change_id` + `superseded_server_seq` for overwrites, optional `base_cursor` for reports |

- Detections are logged for **every** conflicting push attempt (open point 2) — the
  audit log then lists each conflict and its chosen resolution, satisfying the spec
  scenario "an owner reviews the project's audit log".
- Actor: `actor_key_id` = the authenticated key (the resolver / rejecting pusher).

### Project-scoped audit view (open point 1)

`GET /api/v1/projects/{id}/audit` — members only. Returns audit rows for the project:
`WHERE target = <project_id> OR details->>'project_id' = <project_id>` (new db query
`list_project_audit`), newest first, limit 100 (same shape as the existing global
`GET /api/v1/audit`). This captures project lifecycle actions (their target is already
the project id) plus all conflict entries (which carry `project_id` in details).
Limitation: M4 entries whose target is a different id (e.g.,
`project_collaborator_removed` targeting the key id) are not included unless their
details carry `project_id`; M5 writes `project_id` into the details of all new
conflict entries.

## 5. Deferred conflicts (OQ-13)

"Stay out of sync" is client-local: the client keeps the change, flags the record
locally, and re-presents the conflict at the next sync attempt. Hub-side, the only
trace is the one-time `conflict.resolve` audit entry with outcome
`stay_out_of_sync` (reported via §3). No persistent flag, no conflicts table, no
visibility in pull responses. When the client later pushes the change again (with or
without a marker), M4/M5 stateless detection recomputes the conflict from the log —
re-presentation falls out naturally.

## 6. Pull/snapshot responses

Change records in pull and snapshot responses gain the `resolution` field
(`null` or `"overwrite"`), so clients can render resolution attribution
("resolved by …" uses `author_display_name` + `resolution`). Push responses are
unchanged in shape.

## 7. Security notes

- Both mechanisms are member-only; the report endpoint and project audit view check
  membership per request (removal effective immediately, M4 convention).
- The report endpoint cannot store or modify change records — it only appends audit
  rows; a malicious member can only create misleading audit entries about their own
  reports (open point 3 accepts this; audit is attribution).
- Overwrite markers do not bypass authorization: the pusher must be a member, and the
  change is attributed to their key as usual.
- Audit volume: detections log per conflicting attempt; endpoints are rate-limited
  (M4 convention).

## 8. Testing strategy

- **db tests:** resolution column round-trip (insert with/without marker, pull
  includes it); `list_project_audit` filtering.
- **api tests:** overwrite marker stores a previously-conflicting change and sets the
  column; marker without conflict stores normally; detection audit entries written on
  rejection; overwrite audit entry with superseded server info; report endpoint
  validation (bad outcome → 400, non-member → 404) and audit entries for both
  outcomes; project audit view lists detections + resolutions for members and 404s
  non-members; resolution marker visible in pull/snapshot; propagate check: second
  client pulls and sees the resolution change with the marker.
- **Journey/smoke (slice 3):** two-client conflict → user chooses overwrite → marked
  re-push → other client pulls the winning version with the marker; report endpoint
  flow for the other two outcomes.

## 9. Dependencies

None new. (Any addition during apply requires the license-verification step per
`docs/dependencies.md`.)

## 10. Open points (for owner review)

1. **Project-scoped audit view** — new member-only `GET /projects/{id}/audit`
   (recommended, §4) vs relying on the existing global audit list.
2. **Detection audit granularity** — every conflicting push attempt logged
   (recommended) vs deduplicating per (record, field, client).
3. **Report-endpoint trust model** — no validation that a reported outcome matches a
   real conflict (recommended, §3) vs validating with a client-supplied cursor.
4. **Marker on a non-conflicting change** — stored normally, no resolution audit
   (recommended, §2) vs audited as a resolution anyway.
5. **Slice sizing** — three slices in `tasks.md` (recommended).
