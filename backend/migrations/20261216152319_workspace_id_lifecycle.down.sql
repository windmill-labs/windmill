DROP TABLE IF EXISTS workspace_id_release;
ALTER TABLE workspace DROP COLUMN IF EXISTS created_at;
ALTER TABLE workspace DROP COLUMN IF EXISTS is_fork;
