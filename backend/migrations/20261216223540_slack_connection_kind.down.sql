DELETE FROM slack_answered_message;
ALTER TABLE slack_answered_message DROP CONSTRAINT slack_answered_message_pkey,
    DROP COLUMN IF EXISTS workspace_id,
    ADD PRIMARY KEY (slack_team_id, channel_id, ts);
DELETE FROM slack_thread_agent a USING slack_thread_agent b
WHERE a.slack_team_id = b.slack_team_id AND a.channel_id = b.channel_id
    AND a.thread_ts = b.thread_ts AND a.workspace_id > b.workspace_id;
ALTER TABLE slack_thread_agent DROP CONSTRAINT slack_thread_agent_pkey,
    ADD PRIMARY KEY (slack_team_id, channel_id, thread_ts);
ALTER TABLE workspace_settings DROP COLUMN IF EXISTS slack_confirm_by;
ALTER TABLE workspace_settings DROP COLUMN IF EXISTS slack_connection_kind;
