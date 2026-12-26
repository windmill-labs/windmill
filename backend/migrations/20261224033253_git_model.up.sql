CREATE TABLE IF NOT EXISTS git_model (
    workspace_id TEXT PRIMARY KEY REFERENCES workspace(id) ON DELETE CASCADE,
    repo_resource_path TEXT NOT NULL,
    default_branch TEXT NOT NULL DEFAULT 'main',
    enabled_by TEXT NOT NULL,
    enabled_at TIMESTAMPTZ NOT NULL DEFAULT now()
);

CREATE TABLE IF NOT EXISTS git_fork (
    fork_workspace_id TEXT PRIMARY KEY REFERENCES workspace(id) ON DELETE CASCADE,
    parent_workspace_id TEXT NOT NULL REFERENCES workspace(id) ON DELETE CASCADE,
    repo_resource_path TEXT NOT NULL,
    branch TEXT NOT NULL,
    base_sha TEXT NOT NULL,
    state TEXT NOT NULL DEFAULT 'active',
    title TEXT NOT NULL,
    created_by TEXT NOT NULL,
    created_at TIMESTAMPTZ DEFAULT now(),
    UNIQUE (parent_workspace_id, branch)
);
