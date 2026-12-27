# ADR-010: Renditions are uploaded pre-rendered and stored on the local filesystem

- **Status:** Proposed (becomes Accepted when the M2 change is approved)
- **Deciders:** Project owner
- **Date:** 2026-12-27
- **Supersedes:** none (answers OQ-3)

## Context

The gallery serves web-sized renditions only (web-gallery spec); original files,
including RAW, must never be served or stored on the Hub (privacy requirement PRIV-01
in `docs/requirements.md`). Two decisions were open: where renditions are stored
(OQ-3, filesystem vs. S3-compatible object storage) and where they are generated.

## Decision

- **Generation happens on the Lumenark desktop app**, which renders web-sized
  renditions (default max 2048 px on the long edge, JPEG or WebP) and uploads them to
  the Hub over the signed API. **Original files never leave the device.**
- The Hub **validates** uploads (format magic bytes, configured maximum byte size)
  and stores them; it does **not** transcode in M2. Optional Hub-side downscaling of
  oversized uploads (via the `image` crate, subject to license review) is deferred
  and would be a new decision if needed.
- **Storage is the local filesystem**, behind a `RenditionStore` trait so that an
  S3-compatible object-store implementation can be added later without changing the
  gallery or API layers. Storage layout:
  `<data_dir>/renditions/<collection_id>/<photo_id>.<format>`; the data directory is
  configured with `HUB_DATA_DIR`.
- Renditions are served with immutable cache headers and an ETag derived from the
  stored SHA-256, so repeated views never regenerate or re-read unnecessarily.

## Consequences

- OQ-3 is answered by this ADR once the M2 change is approved; S3-compatible storage
  remains a later trait implementation, not a rewrite.
- The Hub never sees original files, which keeps the privacy promise structural
  rather than procedural.
- Operators must back up the rendition directory together with PostgreSQL (backup
  docs in M6); object storage would change that operational model later.
- Clients on slow links upload renditions once; the Hub only stores and serves bytes.
