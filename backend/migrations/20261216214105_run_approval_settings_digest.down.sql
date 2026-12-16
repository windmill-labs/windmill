ALTER TABLE app DROP COLUMN IF EXISTS policy_edited_at;
ALTER TABLE app DROP COLUMN IF EXISTS policy_edited_by;
ALTER TABLE dynamic_select_approval DROP COLUMN IF EXISTS runnable_versions;
ALTER TABLE dynamic_select_approval DROP COLUMN IF EXISTS settings_digest;
