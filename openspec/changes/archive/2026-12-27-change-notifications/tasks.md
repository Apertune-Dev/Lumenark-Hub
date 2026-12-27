# Change Notifications — Tasks

Apply phase plan (proposed; refine when applying). Convention: each slice is an
independently green PR (all five checks), PRs base `main` with locally cumulative
branches, merged in order. No implementation before this change is approved and merged
(ADR-002).

## Slice 1 — Events endpoint (design §2–§5)

- [x] `GET /api/v1/events` SSE stream: bearer auth via the existing middleware,
      multiplexed per API key, membership-filtered hints (collaborators only, checked
      at send time)
- [x] On-connect `head` event per joined project (current log head seq)
- [x] `changes` hint broadcast on change-log append (push path and any other writer)
- [x] Heartbeat comments (~15–25 s); per-key concurrent stream cap (default 4, env
      configurable) with 429 beyond the cap; stream exempt from the per-minute request
      limiter
- [x] Audit entries `events.connect` / `events.disconnect`
- [x] Tests per design §7 (collaborator vs non-collaborator, head seq, heartbeat, cap,
      revocation/removal, pull tests unchanged)
- [x] All five checks green

## Slice 2 — Docs + live smoke

- [x] `docs/api.md`: events endpoint, event format, semantics (hints not data, pull
      remains authoritative)
- [x] `docs/deployment.md`: nginx `proxy_buffering off` + `proxy_read_timeout` for the
      events location; Caddy note; TLS interaction unchanged
- [x] `docs/versioning.md` noted as additive if the policy page lists endpoint classes
      (already covered: new endpoints are additive/minor — no page change needed)
- [x] Live smoke: `curl -N` stream observes a hint pushed by a second client (recorded
      in the PR) — performed in slice 1, recorded in PR #52
- [x] All five checks green

## Slice 3 — Finale

- [x] Merge the delta (`specs/sync/spec.md`) into `openspec/specs/sync/spec.md`
- [x] Archive the change
      (`git mv openspec/changes/change-notifications openspec/changes/archive/<date>-change-notifications/`
      + update links)
- [x] Roadmap/status updated per owner direction (post-roadmap change — owner chose a
      new M7 milestone row, 2026-12-27)
- [x] All five checks green

## Deferred (explicitly not in this change)

- WebSocket transport (open point 1 alternative)
- File-request-ready / membership / share-guest event types (open point 2)
- Browser `EventSource` token mechanism (open point 4)
- Lumenark desktop client implementation (Lumenark repository, its own OpenSpec):
  connect, pull-on-hint, reconnect backoff, polling fallback
- Cross-process pub/sub (single Hub process per database is the assumption)
