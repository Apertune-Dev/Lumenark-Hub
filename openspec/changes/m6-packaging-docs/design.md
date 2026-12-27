# M6: Packaging & Docs — Design

Hub-side technical design for the platform spec: code fixes, TLS peer enforcement,
API version reporting, NOTICE generation, container + package deliverables, and
operations docs. Decisions OQ-14…OQ-18 (2026-12-27) are recorded in
`requirements.md` §7.

## 1. Code fixes (slice 1, OQ-18)

### 1a. Rendition upload body limit

The rendition upload route (`PUT /api/v1/photos/{id}/rendition`) currently falls
under axum's default 2 MiB body limit while its configured cap is
`HUB_MAX_RENDITION_BYTES` (default 10 MiB) — production uploads over 2 MiB would
413. Fix mirrors the M4 relay route: capture `state.max_rendition_bytes` in
`router()` and apply `.layer(axum::extract::DefaultBodyLimit::max(rendition_limit))`
on the rendition `MethodRouter`. The handler's own size check (413 `too_large`)
remains the authoritative cap; the layer just stops axum rejecting earlier.

### 1b. Drop `auth_nonces`

Append-only migration `20261227000108_m6_cleanup.sql`:

```sql
-- M6 cleanup (OQ-18): auth_nonces has been unused since M3.5 replaced
-- ed25519 request signing with bearer API keys (ADR-012). Dropping in a new
-- migration per the project's append-only convention.
DROP TABLE auth_nonces;
```

The project convention defers drops to a later migration — M6 is that migration.
No code references the table (M3.5 removed `record_nonce`/`cleanup_expired_nonces`).

Tests: rendition upload with a body over 2 MiB but under the configured cap
succeeds (regression test for the fix); over the cap still 413; db test asserting
`to_regclass('auth_nonces')` is null after migrations.

## 2. TLS peer enforcement (slice 2, OQ-14, SEC-01)

New middleware `require_tls` (api crate, applied to the whole router like the rate
limit layer):

- Reads `ConnectInfo<SocketAddr>` from request extensions (present when served over
  TCP; the app already uses `into_make_service_with_connect_info`).
- If `AppState.require_tls` is on (default, `HUB_REQUIRE_TLS`, escape hatch `0`) and
  the peer IP is **not** loopback → refuse with **426 Upgrade Required** and a JSON
  error `{"error":{"code":"tls_required","message":"TLS required for non-localhost
  connections; terminate TLS at a same-host reverse proxy or bind to localhost"}}`.
- Requests without peer info (in-process tests) and loopback peers pass — so the
  existing test suite and localhost smoke runs are unaffected, and a same-host
  reverse proxy (Caddy/nginx terminating TLS) keeps working because its upstream
  connections come from loopback.
- `AppState` gains `require_tls: bool` (default true) + `with_require_tls` builder;
  the app binary reads `HUB_REQUIRE_TLS` (default `1`).

Docs (`docs/deployment.md`, slice 4) carry Caddy and nginx examples with automatic
certificates, the same-host proxy note, and the `HUB_REQUIRE_TLS=0` escape hatch for
exotic topologies (e.g., a remote proxy) with the security caveat.

Tests: middleware unit-style api tests with a fabricated `ConnectInfo` extension
(non-loopback peer → 426; loopback → pass; no extension → pass; disabled flag →
pass).

## 3. Version endpoint (slice 2, OQ-17, COMP-01)

`GET /api/v1/version` — **public** group (like `/health`), rate-limited:

```json
{ "api_version": "1", "hub_version": "0.1.0" }
```

- `api_version` is a const (`"1"`, matching the `/api/v1` prefix); `hub_version` is
  `env!("CARGO_PKG_VERSION")`.
- Versioning policy doc (`docs/versioning.md`): `/api/v1` is stable; breaking changes
  ship under `/api/v2` with a deprecation window (old version served for at least one
  minor release); additive changes (new endpoints/fields) are minor; each Lumenark app
  release documents its supported Hub versions in the Lumenark repo. A client
  comparing `api_version` against its supported set reports the mismatch clearly —
  the platform spec scenario.

Tests: endpoint returns 200 with both fields; `api_version == "1"`; rate limiting
applies (public group).

## 4. NOTICE generator (slice 3, licensing.md mandate)

`scripts/generate_notice.py` (Python stdlib only, consistent with
`scripts/check_docs.py`):

- Inputs: `Cargo.lock` (exact versions of the dependency graph) +
  `docs/dependencies.md` (the curated, license-verified table with licenses and
  attribution notes — the project's authoritative license record).
- Output: `NOTICE` at the repo root — Apache-2.0 header, Hub copyright line, and an
  attribution list of every bundled dependency with version + license, plus a note
  that full license texts ship with the distribution where required.
- `--check` mode: regenerates in memory and diffs against the committed `NOTICE`;
  wired into `scripts/check_docs.py` (or as a CI step) so drift fails the docs check.
  licensing.md: "Regenerate NOTICE after changing dependencies… Never edit it by
  hand."
- `NOTICE` is bundled into the container image (`COPY NOTICE`) and both packages.
- Unit tests for the generator join the existing `scripts/test_*.py` suite.

Open point 2 covers the alternative (cargo-about-style tool); the script approach
needs no new tool dependencies and reuses the curated license record.

## 5. Container deliverable (slice 4, OQ-15)

- `Containerfile` (repo root), multi-stage:
  - **Builder:** pinned `rust:1-bookworm` (≥ workspace `rust-version = "1.85"`),
    `cargo build --release -p lumenark-hub-app` with the workspace locked
    (`--locked`).
  - **Runtime:** pinned **`fedora:42`** (owner preference, OQ-15; glibc is
    backward-compatible with the bookworm-built binary — noted in docs;
    `debian:bookworm-slim` is the documented fallback). Installs only
    `ca-certificates`, creates a non-root `hub` user, copies the binary + `NOTICE`,
    `USER hub`, `EXPOSE 8080`, entrypoint the hub binary.
- `compose.yaml`: `db` (postgres:16, volume, healthcheck) + `hub` (build or image,
  `HUB_DATABASE_URL` pointing at db, `HUB_DATA_DIR` on a named volume, port mapping,
  `depends_on` healthy db). Operators put a TLS proxy in front per deployment docs.
- `packaging/quadlet/`: `lumenark-hub.container`, `lumenark-hub-db.container`,
  `lumenark-hub.network` Quadlet units mirroring the compose setup.
- `docs/deployment.md`: container quickstart, Quadlet install, bare-metal section,
  **TLS section with Caddy + nginx automatic-certificate examples**, same-host proxy
  note, `HUB_REQUIRE_TLS` flag, environment variable reference.
- Verification: `podman build` + run the compose stack locally and curl `/api/v1/health`
  and `/api/v1/version` (recorded in the PR; skipped with a note if podman is
  unavailable in the environment).

## 6. Bare-metal packages (slice 5, OQ-16)

- `packaging/debian/`: `control` (package `lumenark-hub`, depends postgresql,
  systemd), `postinst` (enable+start the unit), `lumenark-hub.service` (systemd unit:
  `EnvironmentFile=/etc/lumenark-hub/hub.env`, `ExecStart=/usr/lib/lumenark-hub/hub`,
  `User=hub`, hardening directives), default `hub.env` example.
- `packaging/rpm/lumenark-hub.spec`: equivalent RPM spec (Requires postgresql,
  systemd; %post scriptlet; same unit and env file).
- `scripts/build-packages.sh`: builds the release binary, stages the filesystem
  layout (`/usr/lib/lumenark-hub/hub`, `/usr/lib/systemd/system/lumenark-hub.service`,
  `/usr/share/doc/lumenark-hub/NOTICE`, `/etc/lumenark-hub/hub.env` example), then
  produces `lumenark-hub_<version>_amd64.deb` via `dpkg-deb --build` and
  `lumenark-hub-<version>.x86_64.rpm` via `rpmbuild`.
- Verification: run the script locally where `dpkg-deb`/`rpmbuild` exist (recorded in
  the PR; the dev machine is Fedora so rpmbuild is native; dpkg-deb may need
  installing — noted), inspect package contents (`dpkg-deb -c` / `rpm -qpl`).
- Docs: bare-metal install section in `docs/deployment.md` listing every required
  component (OS, PostgreSQL ≥ the version in compose, systemd) and the install
  commands for both package formats.

## 7. Backup & restore docs (slice 3, REL-02)

`docs/backup-restore.md`: `pg_dump` (custom format) procedures for the Hub database,
what else to back up (the data directory: `renditions/`, `relay/`), restore procedure
(createdb + `pg_restore` + data dir restore + start), and a **verify-a-restore**
checklist (hub starts, migrations report no pending, gallery reachable, row counts
match, a sync pull returns expected cursors). Container and bare-metal variants.

## 8. Security notes

- TLS enforcement fails closed for direct remote plain HTTP; the escape hatch is
  explicit and documented with its risk.
- The version endpoint exposes only the API major and crate version — no
  sensitive data; public like `/health` (open point 3).
- Packages run as a dedicated non-root `hub` user with systemd hardening; the
  container runtime user is non-root; `NOTICE` keeps Apache-2.0 attribution
  obligations visible in every distribution (platform spec licensing scenario).
- No new runtime Rust dependencies are introduced by this design; packaging tooling
  (podman, dpkg-deb, rpmbuild) is build/operator tooling, not Hub dependencies.

## 9. Testing strategy

- Slice 1: regression test for the rendition body limit (over 2 MiB, under cap →
  success; over cap → 413); db test for the dropped table.
- Slice 2: middleware tests (non-loopback → 426, loopback/no-extension/disabled →
  pass); version endpoint tests.
- Slice 3: generator unit tests + `--check` wiring; docs reviewed.
- Slice 4: local image build + compose run + health/version curl (recorded).
- Slice 5: local package builds + content inspection (recorded); full five checks
  green on every slice.

## 10. Dependencies

No new Rust dependencies. New repo tooling: `scripts/generate_notice.py` (stdlib),
`scripts/build-packages.sh` (bash + dpkg-deb/rpmbuild), `Containerfile`,
`compose.yaml`, Quadlet units, packaging metadata. Base images (rust, fedora,
postgres) are build/runtime inputs, not Hub crate dependencies; their licenses are
permissive and noted in the deployment docs.

## 11. Open points (for owner review)

1. **Base image pins** — runtime `fedora:42` + builder `rust:1-bookworm`
   (recommended; debian fallback documented) vs other pins.
2. **NOTICE generator** — dependencies.md + Cargo.lock script (recommended) vs
   cargo-about-style tool.
3. **Version endpoint access** — public (recommended) vs authenticated.
4. **TLS refusal semantics** — 426 + `HUB_REQUIRE_TLS` default on (recommended) vs
   403 / default off.
5. **Package verification** — local builds where tools exist (recommended) vs
   CI-only.
6. **Slice sizing** — five slices in `tasks.md` (recommended).
