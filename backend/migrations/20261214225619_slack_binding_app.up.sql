-- The Slack app and team Slack reported for the workspace's bot token. NULL until Slack has
-- answered for it: rows connected before this column are confirmed on their next request.
ALTER TABLE workspace_settings ADD COLUMN IF NOT EXISTS slack_app_id TEXT;
-- Shown in the workspace's Slack settings after a connection Slack no longer confirms was removed.
ALTER TABLE workspace_settings ADD COLUMN IF NOT EXISTS slack_connection_notice TEXT;
