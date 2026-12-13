-- What spent the tokens: 'chat' (the browser AI chat) or 'agent' (AI agent and
-- decision steps, recorded by the worker). Part of the key so the two never merge
-- into one row and the usage view can filter on it.
ALTER TABLE ai_token_usage ADD COLUMN source VARCHAR(20) NOT NULL DEFAULT 'chat';
-- For 'agent' rows, the step the spend is filed under and the saved agent it ran as ('' when
-- inline). Recorded at run time: a step's link can change later, and its path does not
-- name the agent it links.
ALTER TABLE ai_token_usage ADD COLUMN step TEXT NOT NULL DEFAULT '';
ALTER TABLE ai_token_usage ADD COLUMN agent TEXT NOT NULL DEFAULT '';
ALTER TABLE ai_token_usage DROP CONSTRAINT ai_token_usage_pkey;
ALTER TABLE ai_token_usage
    ADD PRIMARY KEY (workspace_id, day, email, provider, model, session_id, source, step, agent);
