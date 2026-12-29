-- The deployed script whose job recorded the row. Neither table has RLS, so the API decides who
-- reads a row from who can read this script. NULL when no deployed script's job recorded it.
ALTER TABLE materialized_partition ADD COLUMN IF NOT EXISTS script_path VARCHAR(255);
ALTER TABLE materialized_asset_schema ADD COLUMN IF NOT EXISTS script_path VARCHAR(255);

UPDATE materialized_partition m SET script_path = j.runnable_path
  FROM v2_job j
 WHERE j.id = m.job_id AND j.workspace_id = m.workspace_id AND j.kind = 'script';
UPDATE materialized_asset_schema m SET script_path = j.runnable_path
  FROM v2_job j
 WHERE j.id = m.job_id AND j.workspace_id = m.workspace_id AND j.kind = 'script';
