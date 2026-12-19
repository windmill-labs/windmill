-- The security monitor's scan state. One row: the server that holds it locked is the one
-- scanning, so the snapshots below are only ever compared and replaced under that lock.
-- `watched_settings` holds a hash per watched instance setting, never its value: some are secrets.
CREATE TABLE security_monitor_state (
    id INTEGER PRIMARY KEY CHECK (id = 1),
    last_scan_at TIMESTAMPTZ,
    last_settings JSONB,
    privileged JSONB,
    watched_settings JSONB
);
INSERT INTO security_monitor_state (id) VALUES (1);

-- What the monitor raised. Repeats of the same rule and key fold into one row while it stays
-- active, so a burst becomes one alert; evidence names audit ids and token prefixes, never values.
-- Read only by the server: the default privileges granted to windmill_user and windmill_admin are
-- revoked below, so a job's or a user's connection cannot read or forge findings.
CREATE TABLE security_finding (
    id BIGSERIAL PRIMARY KEY,
    rule_id TEXT NOT NULL,
    dedupe_key TEXT NOT NULL,
    severity TEXT NOT NULL,
    workspace_id TEXT,
    summary TEXT NOT NULL,
    evidence JSONB NOT NULL DEFAULT '{}'::jsonb,
    occurrences INTEGER NOT NULL DEFAULT 1,
    first_seen TIMESTAMPTZ NOT NULL DEFAULT now(),
    last_seen TIMESTAMPTZ NOT NULL DEFAULT now(),
    notified_at TIMESTAMPTZ,
    notified_occurrences INTEGER NOT NULL DEFAULT 0
);
CREATE INDEX security_finding_key_idx ON security_finding (rule_id, dedupe_key, last_seen DESC);
CREATE INDEX security_finding_last_seen_idx ON security_finding (last_seen);

REVOKE ALL ON security_monitor_state, security_finding FROM windmill_user, windmill_admin;
REVOKE ALL ON SEQUENCE security_finding_id_seq FROM windmill_user, windmill_admin;
