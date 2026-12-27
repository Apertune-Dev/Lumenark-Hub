-- M3 sharing management & contribution lifecycle (M3 design §6). Append-only:
-- never edit an applied migration.

ALTER TABLE photos ADD COLUMN removed_at TIMESTAMPTZ;

ALTER TABLE ratings ADD COLUMN id UUID NOT NULL DEFAULT gen_random_uuid();
ALTER TABLE ratings ADD COLUMN hidden BOOLEAN NOT NULL DEFAULT false;
CREATE UNIQUE INDEX ratings_id_key ON ratings (id);

ALTER TABLE color_tags ADD COLUMN id UUID NOT NULL DEFAULT gen_random_uuid();
ALTER TABLE color_tags ADD COLUMN hidden BOOLEAN NOT NULL DEFAULT false;
CREATE UNIQUE INDEX color_tags_id_key ON color_tags (id);

CREATE TABLE guest_sessions (
    id UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    share_id UUID NOT NULL REFERENCES shares (id),
    author_name TEXT NOT NULL,
    secret_hash BYTEA NOT NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    expires_at TIMESTAMPTZ NOT NULL,
    UNIQUE (share_id, author_name)
);

CREATE INDEX guest_sessions_secret ON guest_sessions (share_id, secret_hash);
