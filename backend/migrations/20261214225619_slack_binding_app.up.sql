-- The Slack app and team Slack reported for the workspace's bot token. NULL for rows connected
-- before this column: they are matched on their team alone.
ALTER TABLE workspace_settings ADD COLUMN IF NOT EXISTS slack_app_id TEXT;
-- Shown in the workspace's Slack settings while Slack needs to be reconnected.
ALTER TABLE workspace_settings ADD COLUMN IF NOT EXISTS slack_connection_notice TEXT;
