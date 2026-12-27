-- Desktop client support slice 2 (H1): Hub-owner distinction, per-user
-- membership, and ended-membership records. Append-only: never edit an
-- applied migration.

-- The first enrolled user is the Hub owner; users created through project
-- invitation join are not. Enrollment is first-only, so existing
-- installations have exactly one user — mark the earliest-created one.
ALTER TABLE users ADD COLUMN is_hub_owner BOOLEAN NOT NULL DEFAULT false;

UPDATE users SET is_hub_owner = true
WHERE id = (SELECT id FROM users ORDER BY created_at, id LIMIT 1);

-- Membership is now checked per user (all of a user's device keys share
-- access). Removal and leaving set ended_at instead of deleting the row,
-- so the Hub can distinguish former members from strangers (the H8
-- membership_ended answer needs these records).
ALTER TABLE project_collaborators ADD COLUMN ended_at TIMESTAMPTZ;

CREATE INDEX project_collaborators_active
    ON project_collaborators (project_id, user_id) WHERE ended_at IS NULL;
