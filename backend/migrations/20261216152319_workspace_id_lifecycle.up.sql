-- Set by the fork route for a fork that is not a dev workspace or whose id has the fork prefix, and
-- kept when the parent is deleted (the parent FK is then set to NULL). Ids with the fork prefix are
-- backfilled as forks whatever their dev flag: before this column, the prefix was how an orphaned
-- fork was recognised.
ALTER TABLE workspace ADD COLUMN IF NOT EXISTS is_fork BOOLEAN NOT NULL DEFAULT false;
UPDATE workspace SET is_fork = true
WHERE NOT is_fork
  AND (starts_with(id, 'wm-fork-') OR (parent_workspace_id IS NOT NULL AND NOT is_dev_workspace));

-- Where this workspace's history starts: rows a previous holder of the same id left in tables kept
-- after deletion (the audit log) are older. NULL for workspaces created before the column existed.
ALTER TABLE workspace ADD COLUMN IF NOT EXISTS created_at TIMESTAMPTZ;
ALTER TABLE workspace ALTER COLUMN created_at SET DEFAULT now();

-- The last holder of each deleted workspace id, read when the id is taken again.
CREATE TABLE IF NOT EXISTS workspace_id_release (
    workspace_id VARCHAR(50) PRIMARY KEY,
    owner VARCHAR(255) NOT NULL,
    parent_workspace_id VARCHAR(50),
    released_at TIMESTAMPTZ NOT NULL DEFAULT now()
);

GRANT ALL ON workspace_id_release TO windmill_admin;
