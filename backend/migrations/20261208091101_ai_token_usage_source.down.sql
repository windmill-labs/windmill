DELETE FROM ai_token_usage WHERE source <> 'chat';
ALTER TABLE ai_token_usage DROP CONSTRAINT ai_token_usage_pkey;
ALTER TABLE ai_token_usage DROP COLUMN agent;
ALTER TABLE ai_token_usage DROP COLUMN step;
ALTER TABLE ai_token_usage DROP COLUMN source;
ALTER TABLE ai_token_usage
    ADD PRIMARY KEY (workspace_id, day, email, provider, model, session_id);
