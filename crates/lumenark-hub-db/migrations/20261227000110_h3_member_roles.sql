-- Desktop client support slice 3 (H3): project member roles. Append-only:
-- never edit an applied migration.

-- Roles: view < comment+rate < edit. Existing rows keep full rights
-- ('edit'), matching pre-role behavior. The project owner always has all
-- rights and holds no membership row.
ALTER TABLE project_collaborators ADD COLUMN role TEXT NOT NULL DEFAULT 'edit';
ALTER TABLE project_collaborators
    ADD CONSTRAINT project_collaborators_role_check
    CHECK (role IN ('view', 'comment+rate', 'edit'));

-- Invite codes carry the role they grant to the joining/redeeming user.
ALTER TABLE project_invite_codes ADD COLUMN role TEXT NOT NULL DEFAULT 'edit';
ALTER TABLE project_invite_codes
    ADD CONSTRAINT project_invite_codes_role_check
    CHECK (role IN ('view', 'comment+rate', 'edit'));
