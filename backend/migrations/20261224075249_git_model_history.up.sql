-- A cache of the commits Windmill knows of a Git model repository, per workspace: a fork holds
-- its branch's commits, live the arrivals on the default branch (a merge, a direct deploy) and
-- the commits each merge brought in. Git stays the source; this is what history reads.
CREATE TABLE IF NOT EXISTS git_commit (
    workspace_id TEXT NOT NULL REFERENCES workspace(id) ON DELETE CASCADE,
    sha TEXT NOT NULL,
    parents TEXT[] NOT NULL DEFAULT '{}',
    author_name TEXT NOT NULL,
    author_email TEXT,
    windmill_user TEXT,
    committed_at TIMESTAMPTZ NOT NULL,
    message TEXT NOT NULL,
    pr_number BIGINT,
    kind TEXT NOT NULL CHECK (kind IN ('commit', 'merge')),
    approved_by TEXT[] NOT NULL DEFAULT '{}',
    -- Set on a pull request's commit indexed in live: the merge commit that brought it.
    merge_sha TEXT,
    PRIMARY KEY (workspace_id, sha)
);

CREATE INDEX IF NOT EXISTS git_commit_merge_idx ON git_commit (workspace_id, merge_sha)
    WHERE merge_sha IS NOT NULL;

CREATE TABLE IF NOT EXISTS git_commit_item (
    workspace_id TEXT NOT NULL REFERENCES workspace(id) ON DELETE CASCADE,
    sha TEXT NOT NULL,
    kind TEXT NOT NULL,
    path TEXT NOT NULL,
    change TEXT NOT NULL CHECK (change IN ('added', 'modified', 'deleted')),
    version_id BIGINT,
    PRIMARY KEY (workspace_id, sha, kind, path),
    FOREIGN KEY (workspace_id, sha) REFERENCES git_commit (workspace_id, sha) ON DELETE CASCADE
);

CREATE INDEX IF NOT EXISTS git_commit_item_path_idx ON git_commit_item (workspace_id, kind, path);

-- Exchanges with the repository that leave no row of their own (a failed push before its retry,
-- a status set, a streak of failed reads, a deleted fork). Kept in live, so they outlive the fork.
CREATE TABLE IF NOT EXISTS git_event (
    id BIGSERIAL PRIMARY KEY,
    live_workspace_id TEXT NOT NULL REFERENCES workspace(id) ON DELETE CASCADE,
    fork_workspace_id TEXT,
    review_id BIGINT,
    kind TEXT NOT NULL,
    ok BOOLEAN NOT NULL,
    error TEXT,
    actor_email TEXT,
    items JSONB NOT NULL DEFAULT '[]'::jsonb,
    sha TEXT,
    pr_number BIGINT,
    branch TEXT,
    job_id UUID,
    detail TEXT,
    failures INT NOT NULL DEFAULT 1,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT now()
);

CREATE INDEX IF NOT EXISTS git_event_live_idx ON git_event (live_workspace_id, created_at DESC);

GRANT ALL ON git_commit TO windmill_user;
GRANT ALL ON git_commit TO windmill_admin;
GRANT ALL ON git_commit_item TO windmill_user;
GRANT ALL ON git_commit_item TO windmill_admin;
GRANT ALL ON git_event TO windmill_user;
GRANT ALL ON git_event TO windmill_admin;
GRANT ALL ON SEQUENCE git_event_id_seq TO windmill_user;
GRANT ALL ON SEQUENCE git_event_id_seq TO windmill_admin;
