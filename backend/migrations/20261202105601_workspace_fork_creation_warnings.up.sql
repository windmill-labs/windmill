-- What a fork created in the background goes without, such as objects its data table copies could
-- not carry, for whoever polls for it.
ALTER TABLE workspace_fork_creation ADD COLUMN IF NOT EXISTS warnings TEXT[];
