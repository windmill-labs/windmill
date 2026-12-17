-- The version of a deployed runnable whose dynamic select helpers a user approved to run as them.
-- One row per user and runnable: approving a newer version replaces the older one.
CREATE TABLE IF NOT EXISTS dynamic_select_approval (
  workspace_id VARCHAR(50) NOT NULL REFERENCES workspace(id) ON DELETE CASCADE ON UPDATE CASCADE,
  email VARCHAR(255) NOT NULL,
  runnable_kind VARCHAR(10) NOT NULL,
  runnable_path VARCHAR(255) NOT NULL,
  version BIGINT NOT NULL,
  approved_at TIMESTAMPTZ NOT NULL DEFAULT now(),
  PRIMARY KEY (workspace_id, email, runnable_kind, runnable_path)
);
