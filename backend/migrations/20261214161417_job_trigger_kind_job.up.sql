-- Attribution for runs started by another job through its own WM_TOKEN. `v2_job.trigger`
-- holds the id of the job that started the run.
ALTER TYPE job_trigger_kind ADD VALUE IF NOT EXISTS 'job';
