-- A review whose read failed waits before the next one, so failing reviews cannot fill every
-- round of the poller and starve the others.
ALTER TABLE workspace_fork_deployment_request
    ADD COLUMN IF NOT EXISTS poll_failures INT NOT NULL DEFAULT 0,
    ADD COLUMN IF NOT EXISTS poll_after TIMESTAMPTZ;
