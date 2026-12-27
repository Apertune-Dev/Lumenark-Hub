# M6: Packaging & Docs — Tasks

Apply phase plan. Five slices, each an independently green PR (all five checks), all
PRs base `main` with locally cumulative branches, merged in order (M1–M5 convention).
Slices 1–2 are code; slices 3–5 are tooling/docs/packaging with verification steps
recorded in each PR.

## Slice 1 — Code fixes (OQ-18)

- [x] Rendition route body limit: capture `state.max_rendition_bytes` in `router()`
  and apply `DefaultBodyLimit::max(...)` on the rendition `MethodRouter` (design §1a)
- [x] Migration `20261227000108_m6_cleanup.sql`: `DROP TABLE auth_nonces` (design §1b)
- [x] Tests: rendition upload over 2 MiB but under the configured cap succeeds;
  over the cap still 413 `too_large`; db test asserting `to_regclass('auth_nonces')`
  is null after migrations
- [x] `cargo clean -p lumenark-hub-db` after adding the migration; all five checks green

## Slice 2 — TLS peer enforcement + version endpoint (OQ-14, OQ-17)

- [x] `require_tls` middleware (design §2): non-loopback peer + flag on → 426
  `tls_required`; loopback / no peer info / flag off → pass; `AppState.require_tls`
  (default true) + `with_require_tls` builder; app reads `HUB_REQUIRE_TLS` (default 1)
- [x] `GET /api/v1/version` in the public rate-limited group: `{api_version: "1",
  hub_version: env!("CARGO_PKG_VERSION")}` (design §3)
- [x] Tests: middleware matrix (non-loopback → 426, loopback → pass, no extension →
  pass, disabled → pass); version endpoint shape + rate limiting
- [x] All five checks green

## Slice 3 — NOTICE generator + policy/ops docs

- [ ] `scripts/generate_notice.py` (+ `--check` mode) producing `NOTICE` from
  `docs/dependencies.md` + `Cargo.lock` (design §4); commit the generated `NOTICE`
- [ ] Wire `--check` into `scripts/check_docs.py` (or CI) so NOTICE drift fails;
  generator unit tests join `scripts/test_*.py`
- [ ] `docs/versioning.md`: API versioning policy (design §3)
- [ ] `docs/backup-restore.md`: pg_dump/restore procedures + verify-a-restore
  checklist, container and bare-metal variants (design §7, REL-02)
- [ ] All five checks green

## Slice 4 — Container deliverable (OQ-15)

- [ ] `Containerfile`: pinned `rust:1-bookworm` builder (`--locked` release build),
  pinned `fedora:42` runtime (non-root `hub` user, ca-certificates, binary + NOTICE;
  debian fallback documented) (design §5)
- [ ] `compose.yaml` (postgres:16 + hub, volumes, healthcheck, env) + `packaging/quadlet/`
  units
- [ ] `docs/deployment.md`: container quickstart, Quadlet install, environment
  variable reference, **TLS section with Caddy + nginx automatic-certificate
  examples**, same-host proxy note, `HUB_REQUIRE_TLS` escape hatch
- [ ] Verification: `podman build` + compose up + curl `/api/v1/health` and
  `/api/v1/version` (recorded in the PR; note if podman unavailable)
- [ ] All five checks green

## Slice 5 — Packages + finale (OQ-16)

- [ ] `packaging/debian/` (control, postinst, systemd unit, hub.env example) +
  `packaging/rpm/lumenark-hub.spec` (design §6)
- [ ] `scripts/build-packages.sh` producing .deb (dpkg-deb) and .rpm (rpmbuild) from
  the release binary + NOTICE + unit + env example
- [ ] Verification: run the script locally where dpkg-deb/rpmbuild exist; inspect
  contents (`dpkg-deb -c` / `rpm -qpl`) — recorded in the PR
- [ ] `docs/deployment.md` bare-metal section: required components + install commands
  for both package formats
- [ ] Finale: archive the change
  (`git mv openspec/changes/m6-packaging-docs openspec/changes/archive/<date>-m6-packaging-docs/`
  + update links), roadmap M6 row → Done, status paragraph updated
- [ ] All five checks green

## Deferred (explicitly not M6)

- Registry publishing / CI release pipelines for images and packages
- Built-in TLS termination (decided against, OQ-14)
- Lumenark desktop app work (Lumenark repository, its own OpenSpec)
- Hub-to-hub federation, mobile apps, telemetry (out of scope since the initial draft)
