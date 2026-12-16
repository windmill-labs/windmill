-- Which signing secret verifies the requests of the workspace's Slack connection: 'instance' (the
-- instance's Slack app), 'own' (the workspace's own Slack app) or 'unconfirmed' (connected before
-- this column, until Slack names the app of its bot token). NULL when Slack is not connected.
ALTER TABLE workspace_settings ADD COLUMN IF NOT EXISTS slack_connection_kind TEXT;
UPDATE workspace_settings
SET slack_connection_kind = CASE
    WHEN slack_oauth_client_id IS NOT NULL AND slack_signing_secret IS NOT NULL THEN 'own'
    ELSE 'unconfirmed' END
WHERE slack_team_id IS NOT NULL AND slack_connection_kind IS NULL;
