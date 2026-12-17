-- Which signing secret verifies the requests of the workspace's Slack connection: 'instance' (the
-- instance's Slack app), 'own' (the workspace's own Slack app, with its signing secret) or
-- 'unconfirmed' (connected before this column: reached as before, until Slack shows which app its
-- bot token belongs to). NULL when Slack is not connected.
ALTER TABLE workspace_settings ADD COLUMN IF NOT EXISTS slack_connection_kind TEXT;
UPDATE workspace_settings
SET slack_connection_kind = CASE
        WHEN slack_oauth_client_id IS NOT NULL AND slack_signing_secret IS NOT NULL THEN 'own'
        ELSE 'unconfirmed' END,
    slack_app_id = CASE
        WHEN slack_oauth_client_id IS NOT NULL AND slack_signing_secret IS NOT NULL THEN NULL
        ELSE slack_app_id END
WHERE slack_team_id IS NOT NULL AND slack_connection_kind IS NULL;
