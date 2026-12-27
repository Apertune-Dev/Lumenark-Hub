-- M3.5: bearer API key authentication (ADR-012, design §3).
-- Append-only: no columns are dropped. public_key becomes nullable so new
-- bearer keys can be registered without one; key_hash stores the SHA-256 of
-- the client-generated API key. Signing-era rows keep their public_key and
-- get key_hash = NULL — they can no longer authenticate (owner re-enrolls
-- via the recovery flow; proposal decision 2).
ALTER TABLE device_keys ALTER COLUMN public_key DROP NOT NULL;
ALTER TABLE device_keys ADD COLUMN key_hash BYTEA;
CREATE UNIQUE INDEX device_keys_key_hash ON device_keys (key_hash)
    WHERE key_hash IS NOT NULL;
