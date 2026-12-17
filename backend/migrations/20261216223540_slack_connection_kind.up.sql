-- Which signing secret verifies the requests of the workspace's Slack connection: 'instance' (the
-- instance's Slack app), 'own' (the workspace's own Slack app) or 'unconfirmed' (connected through
-- the instance's app before this column, until Slack names the app of its bot token). NULL when
-- Slack is not connected. A connection of a workspace with its own app is an 'own' one, reached
-- with that app's signing secret, with no app recorded until Slack names one at a reconnect.
ALTER TABLE workspace_settings ADD COLUMN IF NOT EXISTS slack_connection_kind TEXT;
UPDATE workspace_settings
SET slack_connection_kind = CASE WHEN slack_oauth_client_id IS NOT NULL THEN 'own'
        ELSE 'unconfirmed' END,
    slack_app_id = CASE WHEN slack_oauth_client_id IS NOT NULL THEN NULL ELSE slack_app_id END
WHERE slack_team_id IS NOT NULL AND slack_connection_kind IS NULL;
