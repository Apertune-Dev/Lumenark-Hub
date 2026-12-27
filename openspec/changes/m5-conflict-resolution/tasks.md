# M5: Conflict Resolution — Tasks

Apply phase plan. Three slices, each an independently green PR (all five checks), all
PRs base `main` with locally cumulative branches, merged in order (M1–M4 convention).
Atomicity constraint (M3.5/M4 lesson): behavior changes and their tests land in the
same slice — do not split the push-marker behavior from its test migration.

## Slice 1 — Resolution column + overwrite marker on push

- [x] Migration `20261227000107_m5_conflict_resolution.sql`: append-only
  `ALTER TABLE project_changes ADD COLUMN resolution TEXT` (design §1)
- [x] db crate: `NewProjectChange`/`ProjectChangeRow` gain `resolution: Option<String>`;
  insert binds it; pull/snapshot queries select it; new `list_project_audit(conn,
  project_id, limit)` query (target = project OR details->>'project_id' = project)
- [x] Push path (routes.rs): `PushChange` gains optional `resolution` field
  (validated: only `"overwrite"` accepted, else per-change `invalid`); phase 1 plans
  marker+conflict as Accept-resolution; phase 2 inserts with the column set
- [x] Audit logging: `conflict.detected` on every conflict rejection;
  `conflict.resolve` (outcome `overwrite`) when a marked change overrides a conflict —
  both with target = project_id and the design §4 details shape
- [x] Pull/snapshot responses expose the `resolution` field on change records
- [x] api tests: marker stores a previously-conflicting change + sets the column;
  marker without conflict stores normally (no resolution audit); detection audit
  entries on rejection; overwrite audit entry with superseded server info; marker
  visible in pull/snapshot; second client pulls the resolution (propagation); db tests
  for the column + project audit query
- [x] `cargo clean -p lumenark-hub-db` after adding the migration; all five checks green

## Slice 2 — Outcome-report endpoint + project audit view

- [ ] `POST /api/v1/projects/{id}/resolutions`: members only; body
  `{record_id, field?, outcome?, base_cursor?}` with outcome ∈ `load_from_server` |
  `stay_out_of_sync` (`overwrite` rejected → 400); authorization before validation;
  writes `conflict.resolve` audit entry (design §3–§4) → 204
- [ ] `GET /api/v1/projects/{id}/audit`: members only; uses `list_project_audit`;
  same row shape as the global audit endpoint (open point 1 — confirm before
  implementing if vetoed)
- [ ] api tests: report endpoint validation matrix (bad outcome, bad field length,
  non-member 404, missing project 404); audit entries for both outcomes with
  attribution; project audit view lists detections + resolutions for members, 404 for
  non-members; report endpoint creates no change records (pull log unchanged)
- [ ] All five checks green

## Slice 3 — Journey, smoke, docs & archive

- [ ] Journey test extension (or new `m5_resolution.rs`): two-client conflict →
  marked re-push (overwrite) → other client pulls the winning version with the
  resolution marker; report-endpoint flows for `load_from_server` and
  `stay_out_of_sync`; re-presentation: re-pushing the deferred change without a
  marker still conflicts (stateless recomputation)
- [ ] Smoke script extended with the M5 flow (conflict → overwrite resolution →
  propagation; outcome reports; project audit view) and run green against the real
  binary
- [ ] `docs/api.md`: M5 section (resolution marker on push, report endpoint, project
  audit view, audit actions)
- [ ] `docs/roadmap.md`: M5 row → Done (on merge)
- [ ] Archive the change: `git mv openspec/changes/m5-conflict-resolution
  openspec/changes/archive/<date>-m5-conflict-resolution/` + update links
- [ ] All five checks green

## Deferred (explicitly not M5)

- The confirmation dialog UX and client-local conflict state (Lumenark repo)
- Persisted conflict state / open-conflict listing (decided against, OQ-11)
- Hub-side validation of reported outcomes (open point 3)
- TLS, packaging, backup/restore (M6); the pre-existing axum 2 MiB body-limit issue
  on rendition uploads (flagged in M4 slice 4; M6 candidate)
