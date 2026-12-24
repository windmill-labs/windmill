-- A deleted fork's exchanges are copied into `git_event` in the transaction that deletes its
-- rows (`copied`); the activity page reads a copy only once its fork is gone.
ALTER TABLE git_event ADD COLUMN IF NOT EXISTS copied BOOLEAN NOT NULL DEFAULT false;

-- A poll's list of a branch's commits drops only rows indexed before it was read.
ALTER TABLE git_commit ADD COLUMN IF NOT EXISTS indexed_at TIMESTAMPTZ NOT NULL DEFAULT now();

-- The activity page and the history read newest first, with a tiebreaker.
DROP INDEX IF EXISTS git_event_live_idx;
CREATE INDEX IF NOT EXISTS git_event_live_at_idx ON git_event (live_workspace_id, updated_at DESC, id DESC);
CREATE INDEX IF NOT EXISTS git_event_poll_idx ON git_event (review_id, id DESC) WHERE kind = 'poll_failed';
CREATE INDEX IF NOT EXISTS git_commit_at_idx ON git_commit (workspace_id, committed_at DESC, sha DESC);
CREATE INDEX IF NOT EXISTS git_deploy_live_idx ON git_deploy (live_workspace_id, merge_sha);
