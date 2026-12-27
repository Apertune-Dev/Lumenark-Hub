# Dependencies and License Review

Authoritative record of third-party crates approved for use in Lumenark Hub, per
[licensing.md](licensing.md). Licenses were verified on 2026-12-27 against the
published crate manifests (the `.crate` files served by crates.io /
static.crates.io), not assumed. `Cargo.lock` is committed and is the resolved
truth at build time.

Standing rules (from licensing.md): review commercial use and redistribution
separately; keep all upstream notices; never add a dependency silently; a person
reviews anything with source, share-alike, patent, font, or data obligations. The
`NOTICE` generator (`scripts/generate_notice.py`, M6 slice 3) reads this file's
Approved table plus `Cargo.toml`/`Cargo.lock` — keep the recorded versions in sync
with the lockfile or the docs check fails.

## Approved

| Crate | Version verified | License (SPDX) | Obligations / notes |
|---|---|---|---|
| axum | 0.8.9 | MIT | Permissive; retain copyright notice. |
| tokio | 1.55.0 | MIT | Permissive. |
| sqlx | 0.9.1 | MIT OR Apache-2.0 | Dual-licensed. In use since the database slice (runtime-tokio, postgres, migrate, macros, uuid, chrono; `json` feature added in M2 for JSONB columns — serde_json, already approved above). |
| sha2 | 0.11.3 | MIT OR Apache-2.0 | Dual-licensed. |
| uuid | 1.30.0 | Apache-2.0 OR MIT | Dual-licensed. |
| serde | 1.0.230 | MIT OR Apache-2.0 | Dual-licensed. |
| serde_json | 1.0.157 | MIT OR Apache-2.0 | Dual-licensed. |
| governor | 0.10.4 | MIT | Rate limiting; the axum middleware is hand-rolled in `lumenark-hub-api` (API slice). |
| tracing | 0.1.45 | MIT | Permissive. |
| thiserror | 2.0.24 | MIT OR Apache-2.0 | Dual-licensed. |
| chrono | 0.4.46 | MIT OR Apache-2.0 | Dual-licensed. Timestamp mapping for sqlx rows. |
| rand | 0.10.5 | MIT OR Apache-2.0 | Dual-licensed. Secure random bytes for pairing/recovery codes (`rand::fill`). |
| tower | 0.5.3 | MIT | Dev-dependency only: HTTP tests via `tower::ServiceExt::oneshot` (api crate). |
| maud | 0.28.0 | MIT OR Apache-2.0 | Compile-time HTML templates for the gallery (ADR-009, M2 slice 3); license verified 2026-12-27 against the published `.crate` manifest. Brings `maud_macros` 0.28.0 (MIT OR Apache-2.0, manifest-verified) and `itoa` (already present transitively via serde_json); optional web-framework integrations not enabled. |
| tokio-stream | 0.1.19 | MIT | Stream adapters (`ReceiverStream`, `StreamExt`) for the change-notifications SSE channel. Already in the resolved graph transitively via sqlx — declaring it direct changes nothing about what is distributed. License verified 2026-12-27 via the crates.io API. |

## Removed

| Crate | Version | License | Reason |
|---|---|---|---|
| ed25519-dalek | 3.0.0 | BSD-3-Clause | Removed in M3.5 (2026-12-27): ADR-012 replaced ed25519-v1 request signing with bearer API keys, so no crate verifies or creates signatures anymore. Was attribution-bearing (BSD-3-Clause) — the M6 `NOTICE` must not list it once no distributed artifact contains it. |
| base64 | 0.23.1 | MIT OR Apache-2.0 | Removed in M3.5 (2026-12-27): only used for signature header encoding, which no longer exists. |

## Evaluated, not approved

| Crate | Version | License | Reason |
|---|---|---|---|
| tower-governor | 0.8.0, 0.7.0 | MIT (LICENSE file, © 2024 Ben Wishovich — verified via docs.rs source) | Every version's `.crate` artifact currently returns 404 `NoSuchKey` from static.crates.io (upstream storage issue), so it cannot be built. Rate limiting uses `governor` directly instead. Re-verify before any future use. |
| askama | 0.16.1 | MIT OR Apache-2.0 (manifest-verified 2026-12-27) | License-compatible, but maud was chosen for the M2 gallery (compile-time HTML in Rust, no template files, escaping by default). Re-evaluate if gallery needs outgrow maud. |
