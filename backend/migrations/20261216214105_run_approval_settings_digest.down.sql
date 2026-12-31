DROP TRIGGER IF EXISTS app_policy_change_trigger ON app;
CREATE TRIGGER app_policy_change_trigger
AFTER UPDATE OF policy ON app
FOR EACH ROW
WHEN (OLD.policy IS DISTINCT FROM NEW.policy)
EXECUTE FUNCTION notify_app_policy_change();
ALTER TABLE app DROP COLUMN IF EXISTS policy_edited_at;
ALTER TABLE app DROP COLUMN IF EXISTS policy_edited_by;
ALTER TABLE dynamic_select_approval DROP COLUMN IF EXISTS runnable_versions;
ALTER TABLE dynamic_select_approval DROP COLUMN IF EXISTS settings_digest;
