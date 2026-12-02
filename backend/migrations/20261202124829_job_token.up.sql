-- The token whose request pushed a job, by the prefix the token list shows. Sparse: only jobs
-- pushed through the API with a token row have one, so flow steps, schedules and triggers write
-- nothing. A side table rather than a `v2_job` column, which the job engine reads on every pull.
-- Lifecycle: removed alongside its job wherever v2_job rows are deleted (delete_jobs, the job
-- export's delete, workspace deletion); no FK, to keep the bulk job delete cheap.
CREATE TABLE IF NOT EXISTS job_token (
    job_id UUID PRIMARY KEY,
    workspace_id VARCHAR(50) NOT NULL,
    token_prefix VARCHAR(10) NOT NULL
);

-- The push runs under user_db when a member starts a job.
GRANT ALL ON job_token TO windmill_admin;
GRANT ALL ON job_token TO windmill_user;
