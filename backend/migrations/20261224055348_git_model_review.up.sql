-- A Git model fork's review is a deployment request whose store is a pull request: these columns
-- mirror the pull request, kept current by the server's poller.
ALTER TABLE workspace_fork_deployment_request
    ADD COLUMN IF NOT EXISTS title TEXT,
    ADD COLUMN IF NOT EXISTS body TEXT,
    ADD COLUMN IF NOT EXISTS pr_number BIGINT,
    ADD COLUMN IF NOT EXISTS pr_url TEXT,
    ADD COLUMN IF NOT EXISTS head_sha TEXT,
    ADD COLUMN IF NOT EXISTS pr_state TEXT,
    ADD COLUMN IF NOT EXISTS mergeable BOOLEAN,
    ADD COLUMN IF NOT EXISTS merged_by TEXT,
    ADD COLUMN IF NOT EXISTS commits JSONB,
    ADD COLUMN IF NOT EXISTS checks JSONB,
    ADD COLUMN IF NOT EXISTS host_etags JSONB NOT NULL DEFAULT '{}'::jsonb,
    ADD COLUMN IF NOT EXISTS status_posted TEXT,
    ADD COLUMN IF NOT EXISTS polled_at TIMESTAMPTZ;

CREATE INDEX IF NOT EXISTS workspace_fork_deployment_request_pr_open_idx
    ON workspace_fork_deployment_request (polled_at)
    WHERE pr_number IS NOT NULL AND closed_at IS NULL;

-- A comment mirrored from the pull request, or posted to it from Windmill.
ALTER TABLE workspace_fork_deployment_request_comment
    ADD COLUMN IF NOT EXISTS host_id BIGINT,
    ADD COLUMN IF NOT EXISTS host_kind TEXT,
    ADD COLUMN IF NOT EXISTS host_author TEXT,
    ADD COLUMN IF NOT EXISTS host_url TEXT,
    ADD COLUMN IF NOT EXISTS file_path TEXT,
    ADD COLUMN IF NOT EXISTS line INT,
    ADD COLUMN IF NOT EXISTS code_line TEXT,
    ADD COLUMN IF NOT EXISTS part TEXT;

CREATE UNIQUE INDEX IF NOT EXISTS workspace_fork_deployment_request_comment_host_idx
    ON workspace_fork_deployment_request_comment (request_id, host_kind, host_id)
    WHERE host_id IS NOT NULL;

-- An approval or a request for changes, bound to the head it was given on: a new head makes it
-- stale. Given in Windmill (`username`) or read from the host (`host_login`).
CREATE TABLE IF NOT EXISTS workspace_fork_deployment_request_approval (
    id BIGSERIAL PRIMARY KEY,
    request_id BIGINT NOT NULL REFERENCES workspace_fork_deployment_request(id) ON DELETE CASCADE,
    state TEXT NOT NULL CHECK (state IN ('approved', 'changes_requested')),
    head_sha TEXT NOT NULL,
    source TEXT NOT NULL CHECK (source IN ('windmill', 'host')),
    username TEXT,
    email TEXT,
    host_login TEXT,
    host_review_id BIGINT,
    body TEXT,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now()
);

CREATE INDEX IF NOT EXISTS workspace_fork_deployment_request_approval_request_idx
    ON workspace_fork_deployment_request_approval (request_id);
CREATE UNIQUE INDEX IF NOT EXISTS workspace_fork_deployment_request_approval_host_idx
    ON workspace_fork_deployment_request_approval (request_id, host_review_id)
    WHERE host_review_id IS NOT NULL;
