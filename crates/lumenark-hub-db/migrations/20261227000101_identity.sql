-- M1 identity schema (design §3). Append-only: never edit an applied migration.

CREATE TABLE users (
    id UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    created_at TIMESTAMPTZ NOT NULL DEFAULT now()
);

CREATE TABLE device_keys (
    id UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    user_id UUID NOT NULL REFERENCES users (id),
    public_key BYTEA NOT NULL UNIQUE,
    label TEXT NOT NULL DEFAULT '',
    algorithm TEXT NOT NULL DEFAULT 'ed25519-v1',
    created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    revoked_at TIMESTAMPTZ
);

CREATE INDEX device_keys_user ON device_keys (user_id);

CREATE TABLE pairing_codes (
    id UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    user_id UUID NOT NULL REFERENCES users (id),
    code_hash BYTEA NOT NULL UNIQUE,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    expires_at TIMESTAMPTZ NOT NULL,
    used_at TIMESTAMPTZ,
    attempts INTEGER NOT NULL DEFAULT 0
);

CREATE TABLE recovery_codes (
    id UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    user_id UUID NOT NULL REFERENCES users (id),
    code_hash BYTEA NOT NULL UNIQUE,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    used_at TIMESTAMPTZ
);

CREATE UNIQUE INDEX recovery_codes_one_active
    ON recovery_codes (user_id) WHERE used_at IS NULL;

CREATE TABLE auth_nonces (
    key_id UUID NOT NULL REFERENCES device_keys (id),
    nonce TEXT NOT NULL,
    expires_at TIMESTAMPTZ NOT NULL,
    PRIMARY KEY (key_id, nonce)
);

CREATE TABLE audit_log (
    id BIGSERIAL PRIMARY KEY,
    actor_key_id UUID REFERENCES device_keys (id),
    action TEXT NOT NULL,
    target TEXT,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    details JSONB
);
