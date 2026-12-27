-- M4 collaboration & sync schema (design §1). Append-only: never edit an applied migration.

-- User-level display name for change attribution (COLLAB-03); snapshotted onto
-- change records at write time by the API layer.
ALTER TABLE users ADD COLUMN display_name TEXT NOT NULL DEFAULT '';

CREATE TABLE projects (
    id UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    owner_user_id UUID NOT NULL REFERENCES users (id),
    name TEXT NOT NULL,
    original_sync_enabled BOOLEAN NOT NULL DEFAULT false,
    file_cache_ttl_seconds INTEGER NOT NULL DEFAULT 86400,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    deleted_at TIMESTAMPTZ
);

CREATE INDEX projects_owner ON projects (owner_user_id);

-- Membership is per device key (collaboration spec: "identified by device key").
CREATE TABLE project_collaborators (
    project_id UUID NOT NULL REFERENCES projects (id),
    key_id UUID NOT NULL REFERENCES device_keys (id),
    user_id UUID NOT NULL REFERENCES users (id),
    added_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    PRIMARY KEY (project_id, key_id)
);

CREATE INDEX project_collaborators_user ON project_collaborators (user_id);

-- Single-use, short-lived invite codes (pairing-code pattern, ADR-004).
-- Attempt-limit invalidation is enforced in queries (attempts < 5), not by
-- rewriting the row, because redeemed_by_key_id is a UUID FK.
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

-- Append-only change log. seq is Hub-assigned (cursor + delivery order);
-- id is client-generated (idempotent push dedup). payload is opaque JSONB,
-- versioned by record_type + schema_version.
CREATE TABLE project_changes (
    seq BIGSERIAL PRIMARY KEY,
    id UUID NOT NULL UNIQUE,
    project_id UUID NOT NULL REFERENCES projects (id),
    record_id UUID NOT NULL,
    record_type TEXT NOT NULL,
    field TEXT,
    revision INTEGER NOT NULL,
    author_key_id UUID NOT NULL REFERENCES device_keys (id),
    author_display_name TEXT NOT NULL DEFAULT '',
    client_timestamp TIMESTAMPTZ NOT NULL,
    schema_version INTEGER NOT NULL DEFAULT 1,
    payload JSONB NOT NULL DEFAULT '{}'::jsonb,
    tombstone BOOLEAN NOT NULL DEFAULT false,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now()
);

CREATE INDEX project_changes_project_seq ON project_changes (project_id, seq);
CREATE INDEX project_changes_record ON project_changes (project_id, record_id, field, seq);

-- Store-and-forward file requests (ADR-011). The relay blob itself lives on
-- the filesystem (storage trait, relay/ prefix), keyed by request id.
CREATE TABLE file_requests (
    id UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    project_id UUID NOT NULL REFERENCES projects (id),
    record_id UUID NOT NULL,
    file_kind TEXT NOT NULL DEFAULT 'original',
    requested_by_key_id UUID NOT NULL REFERENCES device_keys (id),
    status TEXT NOT NULL DEFAULT 'pending',
    created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    ready_at TIMESTAMPTZ,
    delivered_at TIMESTAMPTZ
);

CREATE INDEX file_requests_project_status ON file_requests (project_id, status);
