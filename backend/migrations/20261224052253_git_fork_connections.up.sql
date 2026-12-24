-- What a job in a Git model fork gets when it reads a resource or a secret variable, set per
-- item on the live workspace. Never copied into a fork, never in the repository.
CREATE TABLE IF NOT EXISTS git_fork_rule (
    workspace_id TEXT NOT NULL REFERENCES workspace(id) ON DELETE CASCADE,
    kind TEXT NOT NULL CHECK (kind IN ('resource', 'variable')),
    path TEXT NOT NULL,
    mode TEXT NOT NULL DEFAULT 'none' CHECK (mode IN ('none', 'test', 'live')),
    test_value JSONB,
    updated_by TEXT,
    updated_at TIMESTAMPTZ DEFAULT now(),
    PRIMARY KEY (workspace_id, kind, path)
);

-- Each read by a job of a fork, with what it got: shown on the run page.
CREATE TABLE IF NOT EXISTS git_fork_access (
    job_id UUID NOT NULL,
    workspace_id TEXT NOT NULL REFERENCES workspace(id) ON DELETE CASCADE,
    kind TEXT NOT NULL,
    path TEXT NOT NULL,
    outcome TEXT NOT NULL,
    step TEXT,
    at TIMESTAMPTZ DEFAULT now()
);

CREATE INDEX IF NOT EXISTS git_fork_access_job_idx ON git_fork_access (job_id);
