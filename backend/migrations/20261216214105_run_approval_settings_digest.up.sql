-- Approvals of an app's version (runnable_kind 'app') also cover the app's policy, which can change
-- without a new version (a digest of the policy approved), and the scripts and flows the policy
-- names by path, at the version each had when approved.
ALTER TABLE dynamic_select_approval ADD COLUMN IF NOT EXISTS settings_digest BIGINT;
ALTER TABLE dynamic_select_approval ADD COLUMN IF NOT EXISTS runnable_versions JSONB;

-- Who last changed an app's policy without deploying a new version, which is then no longer the
-- latest version's author's alone.
ALTER TABLE app ADD COLUMN IF NOT EXISTS policy_edited_by VARCHAR(255);
ALTER TABLE app ADD COLUMN IF NOT EXISTS policy_edited_at TIMESTAMPTZ;

-- A run reads the app's inline scripts from the version its cached policy was read with, so a new
-- version evicts that cache as a policy change does.
DROP TRIGGER IF EXISTS app_policy_change_trigger ON app;
CREATE TRIGGER app_policy_change_trigger
AFTER UPDATE OF policy, versions ON app
FOR EACH ROW
WHEN (OLD.policy IS DISTINCT FROM NEW.policy OR OLD.versions IS DISTINCT FROM NEW.versions)
EXECUTE FUNCTION notify_app_policy_change();
