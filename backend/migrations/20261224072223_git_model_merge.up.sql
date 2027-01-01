-- The commit of the repository's default branch that live runs: moved only by a deploy that
-- applied every item of a merge.
ALTER TABLE git_model
    ADD COLUMN IF NOT EXISTS live_sha TEXT,
    ADD COLUMN IF NOT EXISTS live_sha_at TIMESTAMPTZ;

-- One merge of a Git model review and its deploy to live, all items or none. It stays in live's
-- history after its fork is gone, so the fork's id is kept without a foreign key.
CREATE TABLE IF NOT EXISTS git_deploy (
    id BIGSERIAL PRIMARY KEY,
    live_workspace_id TEXT NOT NULL REFERENCES workspace(id) ON DELETE CASCADE,
    fork_workspace_id TEXT NOT NULL,
    review_id BIGINT REFERENCES workspace_fork_deployment_request(id) ON DELETE SET NULL,
    pr_number BIGINT NOT NULL,
    title TEXT NOT NULL,
    head_sha TEXT NOT NULL,
    merge_sha TEXT NOT NULL,
    previous_live_sha TEXT,
    state TEXT NOT NULL CHECK (state IN ('merged', 'deploying', 'deployed', 'failed', 'reverted')),
    error TEXT,
    items JSONB NOT NULL DEFAULT '[]'::jsonb,
    attempts INT NOT NULL DEFAULT 0,
    revert_pr_number BIGINT,
    revert_sha TEXT,
    by_email TEXT NOT NULL,
    by_username TEXT NOT NULL,
    started_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    finished_at TIMESTAMPTZ
);

CREATE INDEX IF NOT EXISTS git_deploy_fork_idx ON git_deploy (fork_workspace_id, id DESC);
CREATE UNIQUE INDEX IF NOT EXISTS git_deploy_review_once ON git_deploy (review_id)
    WHERE review_id IS NOT NULL;
