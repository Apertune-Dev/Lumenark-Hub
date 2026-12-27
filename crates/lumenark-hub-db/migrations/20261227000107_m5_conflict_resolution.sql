-- M5 conflict resolution schema (design §1). Append-only: never edit an applied migration.
-- Resolution marker on change records (OQ-12): NULL = ordinary change;
-- 'overwrite' = stored via the M5 resolution path (push marker, OQ-9).
-- Conflict state itself stays stateless (OQ-11): no conflicts table.
ALTER TABLE project_changes ADD COLUMN resolution TEXT;
