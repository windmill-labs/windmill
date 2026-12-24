DROP INDEX IF EXISTS git_deploy_live_idx;
DROP INDEX IF EXISTS git_commit_at_idx;
DROP INDEX IF EXISTS git_event_poll_idx;
DROP INDEX IF EXISTS git_event_live_at_idx;
CREATE INDEX IF NOT EXISTS git_event_live_idx ON git_event (live_workspace_id, created_at DESC);
ALTER TABLE git_commit DROP COLUMN IF EXISTS indexed_at;
ALTER TABLE git_event DROP COLUMN IF EXISTS copied;
