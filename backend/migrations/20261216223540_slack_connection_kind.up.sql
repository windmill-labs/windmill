-- Which signing secret verifies the requests of the workspace's Slack connection: 'instance' (the
-- instance's Slack app), 'own' (the workspace's own Slack app) or 'unconfirmed' (connected before
-- this column: reached as before until `slack_confirm_by`, unless Slack shows earlier which app its
-- bot token belongs to). NULL when Slack is not connected.
ALTER TABLE workspace_settings ADD COLUMN IF NOT EXISTS slack_connection_kind TEXT;
ALTER TABLE workspace_settings ADD COLUMN IF NOT EXISTS slack_confirm_by TIMESTAMPTZ;
-- An app recorded before this column may have come from a request: none is kept.
UPDATE workspace_settings
SET slack_connection_kind = CASE
        WHEN slack_oauth_client_id IS NOT NULL AND slack_signing_secret IS NOT NULL THEN 'own'
        ELSE 'unconfirmed' END,
    slack_app_id = NULL,
    slack_confirm_by = CASE
        WHEN slack_oauth_client_id IS NOT NULL AND slack_signing_secret IS NOT NULL THEN NULL
        ELSE now() + interval '30 days' END,
    slack_connection_notice = CASE
        WHEN slack_oauth_client_id IS NOT NULL AND slack_signing_secret IS NOT NULL
            THEN slack_connection_notice
        ELSE 'Windmill has not yet confirmed which Slack app this workspace''s Slack connection '
            || 'was made with. Running /windmill once in a channel the bot can post in, such as a '
            || 'public channel it is a member of, or mentioning the bot, confirms it. Unless it is '
            || 'confirmed, the connection stops receiving commands and messages on '
            || to_char(now() + interval '30 days', 'YYYY-MM-DD')
            || '. Reconnect Slack before then to keep it.' END
WHERE slack_team_id IS NOT NULL AND slack_connection_kind IS NULL;

-- A thread's agent and the messages answered are recorded per workspace: workspaces connected to
-- one Slack team through different apps keep their own.
ALTER TABLE slack_thread_agent DROP CONSTRAINT slack_thread_agent_pkey,
    ADD PRIMARY KEY (slack_team_id, channel_id, thread_ts, workspace_id);
DELETE FROM slack_answered_message;
ALTER TABLE slack_answered_message ADD COLUMN IF NOT EXISTS workspace_id VARCHAR(50) NOT NULL DEFAULT '',
    DROP CONSTRAINT slack_answered_message_pkey,
    ADD PRIMARY KEY (slack_team_id, channel_id, ts, workspace_id);
