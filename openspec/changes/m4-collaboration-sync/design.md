# M4: Collaboration & Sync — Design

Hub-side technical contract for collaborative projects, the change log, sync endpoints,
field-level conflict detection, and store-and-forward file requests. All endpoints are
under `/api/v1` and require `Authorization: Bearer <api_key>` (ADR-012). "Member" below
means: the authenticated device key is the project owner's key or appears in
`project_collaborators` for that project.

## 1. Schema (migration `20261227000106_m4_collaboration.sql`, append-only)

```sql
ALTER TABLE users ADD COLUMN display_name TEXT NOT NULL DEFAULT '';

CREATE TABLE projects (
    id UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    owner_user_id UUID NOT NULL REFERENCES users (id),
    name TEXT NOT NULL,
    original_sync_enabled BOOLEAN NOT NULL DEFAULT false,   -- OQ-1: opt-in, default off
    file_cache_ttl_seconds INTEGER NOT NULL DEFAULT 86400,   -- OQ-8: per project, default 1 day
    created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    deleted_at TIMESTAMPTZ
);

CREATE TABLE project_collaborators (
    project_id UUID NOT NULL REFERENCES projects (id),
    key_id UUID NOT NULL REFERENCES device_keys (id),
    user_id UUID NOT NULL REFERENCES users (id),
    added_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    PRIMARY KEY (project_id, key_id)
);

CREATE TABLE project_invite_codes (
    id UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    project_id UUID NOT NULL REFERENCES projects (id),
    code_hash BYTEA NOT NULL UNIQUE,
    created_by_key_id UUID NOT NULL REFERENCES device_keys (id),
    created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    expires_at TIMESTAMPTZ NOT NULL,
    redeemed_by_key_id UUID REFERENCES device_keys (id),
    attempts INTEGER NOT NULL DEFAULT 0
);

CREATE TABLE project_changes (
    seq BIGSERIAL PRIMARY KEY,                     -- Hub-assigned: cursor + delivery order
    id UUID NOT NULL UNIQUE,                        -- client-generated: idempotent push dedup
    project_id UUID NOT NULL REFERENCES projects (id),
    record_id UUID NOT NULL,                        -- stable record ID (photo, comment, ...)
    record_type TEXT NOT NULL,                      -- photo|comment|rating|color_tag|keyword|metadata_field|edit_graph|project
    field TEXT,                                     -- NULL = record-level change (e.g. tombstone)
    revision INTEGER NOT NULL,
    author_key_id UUID NOT NULL REFERENCES device_keys (id),
    author_display_name TEXT NOT NULL DEFAULT '',   -- snapshot at write time
    client_timestamp TIMESTAMPTZ NOT NULL,          -- author device UTC clock
    schema_version INTEGER NOT NULL DEFAULT 1,      -- edit-graph compatibility
    payload JSONB NOT NULL DEFAULT '{}'::jsonb,      -- opaque, versioned by record_type+schema_version
    tombstone BOOLEAN NOT NULL DEFAULT false,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now()
);

CREATE INDEX project_changes_project_seq ON project_changes (project_id, seq);
CREATE INDEX project_changes_record ON project_changes (project_id, record_id, field, seq);

CREATE TABLE file_requests (
    id UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    project_id UUID NOT NULL REFERENCES projects (id),
    record_id UUID NOT NULL,                        -- which photo's file
    file_kind TEXT NOT NULL DEFAULT 'original',     -- original|rendition
    requested_by_key_id UUID NOT NULL REFERENCES device_keys (id),
    status TEXT NOT NULL DEFAULT 'pending',         -- pending|ready|delivered|cancelled
    created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    ready_at TIMESTAMPTZ,
    delivered_at TIMESTAMPTZ
);

CREATE INDEX file_requests_project_status ON file_requests (project_id, status);
```

Design notes:

- **Membership is per device key** (`PRIMARY KEY (project_id, key_id)`), matching the
  collaboration spec ("identified by device key"; removal revokes "that device key").
  `user_id` is denormalized for owner-side listing and attribution queries.
- **`seq` (BIGSERIAL)** is global-monotonic; per-project ordering is `(project_id, seq)`.
  It is the sync cursor and pull delivery order. The spec-mandated deterministic
  application order — record, then revision, then timestamp, then author key — is
  carried on each record (`record_id`, `revision`, `client_timestamp`, `author_key_id`)
  so every client folds the same log into the same state regardless of arrival order.
- **`id` UNIQUE** enforces idempotent push: a retried push with the same change ID is a
  no-op (dedup on the globally unique change ID, sync spec).
- **`author_display_name` snapshot** preserves attribution across renames and key
  revocation; `author_key_id` preserves the device-key attribution.
- **`payload` is opaque JSONB** — the Hub stores and relays but does not validate
  Lumenark-internal structures (open point 2). `record_type` + `schema_version` version
  it; incompatible edit-graph versions are reported by clients, not corrupted (spec).
- **No drops**: project deletion sets `projects.deleted_at` and writes tombstone change
  records; file-request cleanup deletes rows only via housekeeping (below).

## 2. Projects & invitations

| Endpoint | Access | Purpose |
|---|---|---|
| `POST /api/v1/projects` | any active key | Create project `{name, original_sync_enabled?, file_cache_ttl_seconds?}`; owner = key's user; owner's key is implicitly a member |
| `GET /api/v1/projects` | any active key | List projects owned or collaborated on (deleted excluded) |
| `GET /api/v1/projects/{id}` | member | Project info: settings, collaborators (key id, label, display name, added_at) |
| `PATCH /api/v1/projects/{id}` | owner | Update name / `original_sync_enabled` / `file_cache_ttl_seconds` (settings changes are audit-logged) |
| `DELETE /api/v1/projects/{id}` | owner | Soft-delete: `deleted_at` set, tombstone change records written (`record_type='project'`, `tombstone=true`), memberships revoked |
| `POST /api/v1/projects/{id}/invite-codes` | owner | Create invite code → `{code, expires_at}`; TTL 15 min, single-use, SHA-256 hashed at rest, attempt-limited (pairing-code pattern, ADR-004) |
| `POST /api/v1/projects/invitations/redeem` | any active key | `{code}` → membership for the authenticated key; consumed atomically; redeeming own project's code is rejected |
| `GET /api/v1/projects/{id}/collaborators` | member | List collaborators |
| `DELETE /api/v1/projects/{id}/collaborators/{key_id}` | owner | Remove collaborator, effective immediately; owner's own keys cannot be removed |
| `PATCH /api/v1/identity/display-name` | any active key | Set own `users.display_name` (used for change attribution snapshots) |

Authorization rules: every project-scoped endpoint checks membership; owner-only
endpoints additionally check `owner_user_id`. Non-members receive 404 (no existence
leak, same convention as shares). Removed collaborators' pushes are rejected with 403;
their existing change records remain, attributed.

**Open point 1 (invitation mechanism):** invite codes recommended — they mirror the
pairing flow users already know and avoid out-of-band key-ID sharing. Alternative:
owner adds a collaborator directly by key ID. Direct-add can be added later without
breaking the code flow.

## 3. Change records & sync endpoints

### Push

`POST /api/v1/projects/{id}/changes` — member only.

```json
{
  "base_cursor": 123,
  "changes": [
    {
      "id": "<uuid, client-generated>",
      "record_id": "<uuid>",
      "record_type": "metadata_field",
      "field": "caption",
      "revision": 4,
      "client_timestamp": "2026-12-27T10:00:00Z",
      "schema_version": 1,
      "payload": { "value": "New caption" },
      "tombstone": false
    }
  ]
}
```

Response `200`:

```json
{
  "results": [
    { "id": "<uuid>", "status": "accepted", "seq": 124 },
    { "id": "<uuid>", "status": "duplicate" },
    { "id": "<uuid>", "status": "conflict", "record_id": "...", "field": "caption",
      "server_seq": 120, "server_revision": 3, "server_author_key_id": "..." }
  ],
  "cursor": 124
}
```

- **Idempotency:** a change whose `id` already exists in the project log is reported
  `duplicate` and not re-stored (retry after lost response is safe).
- **Conflict detection (M4 scope — detection only):** for each incoming change, the Hub
  looks for server changes to the same `(record_id, field)` with `seq > base_cursor`
  (field `NULL` scopes record-level changes). If one exists with a different change ID,
  the incoming change is **not stored** and is reported `conflict` with the server
  side's sequencing info. Concurrent changes to different fields or different records
  are accepted and merge without user involvement (sync spec). The client keeps
  conflicting changes locally — the default is "stay out of sync" until M5 adds the
  resolution dialog and endpoints.
- **Attribution:** `author_key_id` = authenticated key; `author_display_name` snapshotted
  from `users.display_name` at write time; `client_timestamp` is taken from the record
  (author device UTC clock) — the Hub does not rewrite it.
- Removed collaborators and non-members: 403/404; nothing is stored.
- Batch atomicity: each change is independent (per-change results); a malformed change
  is reported `invalid` with an error message and does not affect others.

### Pull

`GET /api/v1/projects/{id}/changes?since=<cursor>&limit=<n>` — member only.

Response `200`:

```json
{
  "changes": [ { "seq": 124, "id": "...", "record_id": "...", "record_type": "...",
                 "field": "caption", "revision": 4, "author_key_id": "...",
                 "author_display_name": "Henri", "client_timestamp": "...",
                 "schema_version": 1, "payload": {...}, "tombstone": false } ],
  "cursor": 124,
  "pending_file_requests": [ { "id": "...", "record_id": "...", "file_kind": "original",
                               "requested_by_key_id": "...", "created_at": "..." } ]
}
```

- Returns changes with `seq > since` ordered by `seq` (delivery order), up to `limit`
  (default 500, max 1000); `cursor` = highest returned seq (or `since` if none). The
  client advances its cursor only after applying (interrupted sync resumes from the
  last consistent cursor — sync spec).
- `pending_file_requests` lists open file requests in the project so a syncing
  collaborator learns what files are wanted (see §4); a holder fulfills them out of
  band via the upload endpoint.

### Baseline snapshot

`GET /api/v1/projects/{id}/snapshot` — member only. Returns the **complete change log**
(`since=0` semantics, paginated) plus the current cursor. The client folds it into full
current project state and sets its initial cursor (sync spec: baseline sync). The Hub
does not fold state itself (payload opacity, open point 2); **Hub-side log compaction**
(periodic snapshot records so baselines stay small) is explicitly deferred — flagged as
a future optimization, not M4 scope.

**Open point 3 (ordering):** Hub `seq` for cursors/delivery + deterministic sort keys on
each record for client application order — recommended; satisfies both "Hub SHALL order
deterministically" and cursor-based incremental pull.

## 4. File requests (store-and-forward, ADR-011 + OQ-8)

Flow: requester → Hub queue → holder uploads on next sync → requester downloads → Hub
deletes relay copy.

| Endpoint | Access | Purpose |
|---|---|---|
| `POST /api/v1/projects/{id}/file-requests` | member | `{record_id, file_kind?}` → create request (status `pending`). Collaborators only (OQ-8a) |
| `GET /api/v1/file-requests/{id}` | requester or owner | Status: `pending` / `ready` / `delivered` / `cancelled` |
| `PUT /api/v1/file-requests/{id}/file` | member (not the requester's own pending request... any member except the requester key may fulfill; the requester key itself may also fulfill if it actually holds the file) | Holder uploads file bytes (body = file, `Content-Type: application/octet-stream`); Hub stores to relay storage, marks `ready` |
| `GET /api/v1/file-requests/{id}/file` | requester key only | Download bytes when `ready` (409 while `pending`); marks `delivered` and **deletes the relay copy** after successful response |
| `DELETE /api/v1/file-requests/{id}` | requester or owner | Cancel; deletes any relay copy |

- **Queue until holder online (OQ-8c):** a `pending` request simply waits; it is surfaced
  to every syncing member via the pull response's `pending_file_requests`. When any
  member holding the file syncs and uploads it, the request becomes `ready` and the
  requester gets the bytes on their next `GET` (or push/pull cycle).
- **Authorization (OQ-8a):** every endpoint checks project membership; download is
  restricted to the requesting key; non-members get 404.
- **Relay storage:** filesystem via the existing storage trait under a `relay/` prefix,
  keyed by request ID; **relay copy deleted after delivery or cancellation**. Config:
  `HUB_RELAY_DIR` (default `<data>/relay`), `HUB_MAX_FILE_RELAY_BYTES` (upload size
  cap — **open point 6**: originals are large; proposed default 512 MiB, configurable;
  renditions are small). Uploads beyond the cap → 413.
- **Housekeeping:** `pending` requests older than `HUB_FILE_REQUEST_TTL_SECONDS`
  (default 7 days) are cancelled and relay copies purged (startup + periodic task, same
  pattern as nonce cleanup). This bounds Hub disk usage; it does not affect client
  caches (TTL enforcement is client-side per OQ-8b).
- **Entry stays, re-fetchable (OQ-8d):** nothing in the Hub removes project membership
  or change records when a file request completes or a client cache expires; a new
  request for the same `record_id` is always accepted from a member.
- **Original-file sync setting (OQ-1):** `projects.original_sync_enabled` is stored and
  exposed in project info; bulk original transfer mechanics are Lumenark-repo scope. The
  Hub does not itself push originals to collaborators in M4.

## 5. Photo & project deletion notices

- Photo deletion = ordinary change record (`record_type='photo'`, `tombstone=true`,
  `field=NULL`) pushed by the deleting client; the Hub stores and propagates it like any
  change. Client reaction (wipe local edits/metadata, keep photo in project, keep file
  until cache TTL — ADR-011) is Lumenark-repo scope; the Hub never commands file
  deletion.
- Project deletion (`DELETE /api/v1/projects/{id}`) writes tombstone records and revokes
  membership; no client files are touched by the Hub.

## 6. Security notes

- All endpoints behind the bearer middleware (ADR-012); membership checked per request
  against `project_collaborators` + ownership — removal is effective immediately because
  authorization is not cached.
- Invite codes: SHA-256 hash at rest, 15-minute TTL, single-use, attempt-limited,
  rate-limited by the existing per-route governor limits; codes are shown once.
- No existence leaks: non-member access to project-scoped resources returns 404.
- File relay uploads count against `HUB_MAX_FILE_RELAY_BYTES` and route rate limits;
  relay files are deleted after delivery/cancel/expiry.
- All project/settings/membership mutations are audit-logged (`audit_log`), continuing
  the M1 convention; conflict **resolutions** will be audit-logged in M5 (spec).
- Change payloads are opaque to the Hub — a malicious collaborator can only corrupt
  their own contributions' payloads, which clients validate by `record_type` +
  `schema_version` (edit-graph compatibility requirement).

## 7. Testing strategy

- **db tests** (`#[sqlx::test]`): schema constraints, idempotent-push dedup, cursor
  pagination, conflict-detection query semantics, invite-code single-use/expiry,
  membership revocation.
- **api tests** (existing `TestClient` pattern): full journey — owner creates project,
  creates invite code, second key redeems, both push/pull changes, conflict detected on
  competing field edit, merge on different fields, collaborator removed → pushes
  rejected, file request queued → fulfilled by holder → downloaded by requester → relay
  copy gone, non-member 404s, baseline snapshot returns full log.
- **Journey/smoke**: extend the smoke script with a two-key collaboration flow (bearer
  curl), run against the real binary like M3.5.

## 8. Dependencies

None new. Relay storage reuses the existing filesystem storage trait; hashing reuses
`sha2`; JSON via `serde_json`; IDs via `uuid`. (Confirmed against
`docs/dependencies.md`; any addition during apply requires the license-verification
step.)

## 9. Open points (for owner review)

1. Invitation mechanism: invite codes (recommended) vs direct key-ID add.
2. Payload opacity + baseline = full log; compaction deferred (recommended).
3. Ordering: Hub seq cursors + deterministic sort keys on records (recommended).
4. Conflict contract: per-change results, conflicting changes not stored (recommended;
   resolution in M5).
5. Display-name model: `users.display_name` + self-service endpoint + write-time
   snapshot (recommended; required by the attribution requirement — no user-level
   display name exists today).
6. Relay storage/limits: filesystem `relay/` prefix, delete-after-delivery,
   `HUB_MAX_FILE_RELAY_BYTES` default 512 MiB, request TTL 7 days (recommended).
7. Slice sizing: five slices in `tasks.md` (recommended).
