-- Desktop client support slice 4 (H8): files on members' computers.
-- Append-only: never edit an applied migration.

-- Per-project opt-in for propagating photo file deletion to other members'
-- computers (default off: received files are never deleted automatically).
ALTER TABLE projects ADD COLUMN propagate_file_deletion BOOLEAN NOT NULL DEFAULT false;

-- Hub-stamped flag on accepted photo tombstones: set to the project's
-- propagate_file_deletion value at accept time. Client-sent values are
-- ignored; all other record types and all pre-existing rows keep false.
ALTER TABLE project_changes ADD COLUMN delete_files BOOLEAN NOT NULL DEFAULT false;
