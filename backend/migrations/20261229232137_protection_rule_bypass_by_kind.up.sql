ALTER TABLE workspace_protection_rule
    ADD COLUMN IF NOT EXISTS bypass_by_kind JSONB NOT NULL DEFAULT '{}'::jsonb;
