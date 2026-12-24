DROP TRIGGER IF EXISTS git_fork_merging_script ON script;
DROP TRIGGER IF EXISTS git_fork_merging_flow_version ON flow_version;
DROP TRIGGER IF EXISTS git_fork_merging_flow ON flow;
DROP TRIGGER IF EXISTS git_fork_merging_app_version ON app_version;
DROP FUNCTION IF EXISTS git_fork_refuse_deploy_while_merging();
DROP TABLE IF EXISTS git_fork_person_edit;
DELETE FROM git_deploy WHERE state IN ('merging', 'reverting', 'revert_failed');
ALTER TABLE git_deploy DROP COLUMN IF EXISTS state_at;
ALTER TABLE git_deploy DROP CONSTRAINT IF EXISTS git_deploy_state_check;
ALTER TABLE git_deploy ADD CONSTRAINT git_deploy_state_check CHECK (state IN (
    'merged', 'deploying', 'deployed', 'failed', 'reverted'));
ALTER TABLE git_deploy ALTER COLUMN merge_sha SET NOT NULL;
