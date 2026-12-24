CREATE TABLE IF NOT EXISTS git_push (
    id UUID PRIMARY KEY,
    workspace_id TEXT NOT NULL REFERENCES workspace(id) ON DELETE CASCADE,
    branch TEXT NOT NULL,
    items JSONB NOT NULL DEFAULT '[]'::jsonb,
    message TEXT NOT NULL,
    author_email TEXT NOT NULL,
    job_id UUID,
    state TEXT NOT NULL DEFAULT 'pending',
    sha TEXT,
    error TEXT,
    attempts INT NOT NULL DEFAULT 0,
    next_retry_at TIMESTAMPTZ,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT now()
);

CREATE INDEX IF NOT EXISTS git_push_workspace_created_idx ON git_push (workspace_id, created_at DESC);
CREATE INDEX IF NOT EXISTS git_push_job_idx ON git_push (job_id);
CREATE INDEX IF NOT EXISTS git_push_retry_idx ON git_push (next_retry_at) WHERE state = 'failed';
