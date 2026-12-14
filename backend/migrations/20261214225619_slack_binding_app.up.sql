-- The Slack app and team Slack reported for the workspace's bot token. NULL until Slack has
-- answered for it: rows connected before this column are confirmed in the background or on use.
ALTER TABLE workspace_settings ADD COLUMN IF NOT EXISTS slack_app_id TEXT;
-- Shown in the workspace's Slack settings while Slack needs to be reconnected.
ALTER TABLE workspace_settings ADD COLUMN IF NOT EXISTS slack_connection_notice TEXT;
