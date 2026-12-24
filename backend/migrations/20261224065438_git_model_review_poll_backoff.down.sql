ALTER TABLE workspace_fork_deployment_request
    DROP COLUMN IF EXISTS poll_failures,
    DROP COLUMN IF EXISTS poll_after;
