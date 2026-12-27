-- Align audit_log.target with its Rust type (Uuid): design §3 refinement.
-- Append-only follow-up to 20261227000101_identity.sql; existing rows hold
-- UUID strings or NULL, so the cast is safe.

ALTER TABLE audit_log
    ALTER COLUMN target TYPE UUID
    USING target::uuid;
