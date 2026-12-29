-- Medium-severity findings wait here for the hourly digest instead of being sent one by one.
ALTER TABLE security_finding ADD COLUMN digest_pending BOOLEAN NOT NULL DEFAULT false;
ALTER TABLE security_monitor_state ADD COLUMN last_digest_at TIMESTAMPTZ;
