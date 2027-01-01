DROP TRIGGER IF EXISTS git_fork_follow_variable ON variable;
DROP TRIGGER IF EXISTS git_fork_follow_resource ON resource;
DROP FUNCTION IF EXISTS git_fork_follow_item();
DROP INDEX IF EXISTS git_fork_access_once;
CREATE INDEX IF NOT EXISTS git_fork_access_job_idx ON git_fork_access (job_id);
DROP TABLE IF EXISTS git_fork_origin;
