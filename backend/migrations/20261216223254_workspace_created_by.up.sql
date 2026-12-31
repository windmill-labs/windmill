-- The account that created the workspace, which its admins cannot change.
ALTER TABLE workspace ADD COLUMN IF NOT EXISTS created_by VARCHAR(255);
UPDATE workspace SET created_by = owner WHERE created_by IS NULL;
