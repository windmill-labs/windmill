DROP TABLE IF EXISTS workspace_fork_deployment_request_approval;
DROP INDEX IF EXISTS workspace_fork_deployment_request_comment_host_idx;
ALTER TABLE workspace_fork_deployment_request_comment
    DROP COLUMN IF EXISTS host_id,
    DROP COLUMN IF EXISTS host_kind,
    DROP COLUMN IF EXISTS host_author,
    DROP COLUMN IF EXISTS host_url,
    DROP COLUMN IF EXISTS file_path,
    DROP COLUMN IF EXISTS line,
    DROP COLUMN IF EXISTS code_line,
    DROP COLUMN IF EXISTS part;
DROP INDEX IF EXISTS workspace_fork_deployment_request_pr_open_idx;
ALTER TABLE workspace_fork_deployment_request
    DROP COLUMN IF EXISTS title,
    DROP COLUMN IF EXISTS body,
    DROP COLUMN IF EXISTS pr_number,
    DROP COLUMN IF EXISTS pr_url,
    DROP COLUMN IF EXISTS head_sha,
    DROP COLUMN IF EXISTS pr_state,
    DROP COLUMN IF EXISTS mergeable,
    DROP COLUMN IF EXISTS merged_by,
    DROP COLUMN IF EXISTS commits,
    DROP COLUMN IF EXISTS checks,
    DROP COLUMN IF EXISTS host_etags,
    DROP COLUMN IF EXISTS status_posted,
    DROP COLUMN IF EXISTS polled_at;
