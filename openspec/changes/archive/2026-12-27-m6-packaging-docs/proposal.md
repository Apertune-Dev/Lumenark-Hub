# M6: Packaging & Docs — Proposal

## Why

M1–M5 delivered the Hub server: web gallery, sharing, bearer auth, collaboration &
sync, and conflict resolution — 106 tests and a live smoke suite green. What remains
before the Hub is genuinely self-hostable is the **platform spec**: two deployment
modes (podman container and bare-metal packages), enforced TLS for non-localhost
connections (SEC-01 — bearer keys are replayable if intercepted), a machine-readable
API version (COMP-01), a generated `NOTICE` bundled into distributions (licensing.md
already mandates the generator and its checks), and backup/restore documentation
(REL-02). M6 also lands two code fixes flagged during earlier milestones. After M6,
every normative requirement in the repository has a delivered implementation.

## What Changes

### Decided design questions (owner answers, 2026-12-27)

- **OQ-14 — TLS enforcement:** peer-address enforcement in code. The Hub refuses
  plain-HTTP requests whose TCP peer is non-localhost (direct remote connections);
  localhost peers — including a same-host reverse proxy terminating TLS — are allowed.
  Deployment docs provide Caddy/nginx examples with automatic certificates. A config
  flag (`HUB_REQUIRE_TLS`) relaxes this for exotic setups (e.g., a remote proxy).
- **OQ-15 — container deliverable:** multi-stage `Containerfile` with a pinned Rust
  build stage and a **Fedora runtime base** (owner preference; `debian:bookworm-slim`
  as the documented fallback if the Fedora base proves significantly more effort —
  it is not expected to), non-root runtime user, `NOTICE` bundled, plus `compose.yaml`
  (hub + postgres) and a Quadlet example and deployment docs.
- **OQ-16 — bare-metal deliverable:** **.deb/.rpm packages** (owner choice) built by
  repo scripts from the compiled binary + generated `NOTICE` + systemd unit, with
  docs listing every required software component.
- **OQ-17 — API version reporting:** public, rate-limited `GET /api/v1/version`
  returning `{api_version, hub_version}`, plus a versioning policy doc (breaking
  changes bump to `/api/v2` with a deprecation window; Lumenark releases document
  supported Hub versions in the Lumenark repo).
- **OQ-18 — M6 scope:** includes both flagged code fixes — the rendition upload
  route's body limit (axum's default 2 MiB vs the configured 10 MiB cap) and dropping
  the unused `auth_nonces` table (deferred drop, append-only migration).

Recorded in `docs/requirements.md` §7 as OQ-14…OQ-18.

### Hub-side scope (this repository)

1. **Code fixes (slice 1):** `DefaultBodyLimit` on the rendition upload route matching
   `HUB_MAX_RENDITION_BYTES` (the relay route got its own limit in M4; renditions did
   not — production uploads over 2 MiB would 413); append-only migration dropping
   `auth_nonces` (unused since M3.5); tests for both.
2. **TLS peer enforcement (slice 2):** middleware refusing non-localhost plain-HTTP
   peers with `426 Upgrade Required` and a clear message; `HUB_REQUIRE_TLS` config
   (default on); in-process tests (no peer info) and localhost smoke runs unaffected.
3. **Version endpoint (slice 2):** `GET /api/v1/version` (public, rate-limited like
   `/health`) returning `{api_version: "1", hub_version: <crate version>}`.
4. **NOTICE generator (slice 3):** `scripts/generate_notice.py` producing `NOTICE`
   from `docs/dependencies.md` + `Cargo.lock` (offline, deterministic, consistent with
   the project's license-verification workflow), with a `--check` mode wired into the
   docs check / CI — fulfilling licensing.md's "generator and its checks" mandate.
   `NOTICE` is never hand-edited.
5. **Docs (slice 3):** API versioning policy; backup/restore procedures with restore
   verification (REL-02).
6. **Container (slice 4):** `Containerfile` (pinned Rust builder + pinned Fedora
   runtime, non-root, NOTICE bundled), `compose.yaml` (hub + postgres + volumes),
   Quadlet units, `docs/deployment.md` with Caddy/nginx automatic-certificate TLS
   examples and the same-host proxy note; local image build + run verification.
7. **Packages (slice 5):** `packaging/` with debian control/postinst and an RPM spec,
   `scripts/build-packages.sh` producing .deb and .rpm from the compiled binary +
   NOTICE + systemd unit; local build verification where dpkg-deb/rpmbuild exist;
   finale: archive + roadmap.

### Spec deltas

None required — the platform spec's scenarios are normative and this design
implement them as written (TLS refusal, container/bare-metal modes, version
reporting, NOTICE in distributions, backup/restore docs). The mechanism decisions
are recorded here and in `requirements.md` §7 (OQ-14…OQ-18).

## Open Points for Owner Review

Recommendations in `design.md` §11; veto or confirm before merging:

1. **Base image pins** — runtime `fedora:42` (recommended, per your Fedora
   preference) with builder `rust:1-bookworm`; glibc compatibility note documented;
   `debian:bookworm-slim` runtime as the fallback.
2. **NOTICE generator inputs/format** — script driven by `docs/dependencies.md` +
   `Cargo.lock` (recommended, offline and consistent with the license workflow) vs a
   cargo-about-style tool dependency.
3. **Version endpoint access** — public like `/health` (recommended) vs authenticated.
4. **TLS refusal semantics** — `426 Upgrade Required` with a clear message and
   `HUB_REQUIRE_TLS` default **on** (recommended) vs `403` / default off.
5. **Package verification** — build .deb/.rpm locally where dpkg-deb/rpmbuild exist
   (recommended) vs CI-only builds.
6. **Slice sizing** — five slices proposed in `tasks.md` (recommended).

## Scope (non-goals for M6)

- Registry publishing / CI release pipelines for images and packages (local build +
  docs; publishing can follow later).
- Built-in TLS termination (decided against, OQ-14).
- Mobile apps, federation, telemetry (out of scope since the initial draft).
- Any Lumenark desktop application code (Lumenark repository).
- New runtime Rust dependencies (all recommended mechanisms need none; any addition
  requires the license-verification step).
