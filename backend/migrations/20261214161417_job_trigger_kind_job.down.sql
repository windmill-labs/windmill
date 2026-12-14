-- Postgres cannot drop an enum value, so 'job' stays in job_trigger_kind on rollback.
SELECT 1;
