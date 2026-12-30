ALTER TABLE workspace_protection_rule
    ADD COLUMN IF NOT EXISTS kind_bypassers JSONB NOT NULL DEFAULT '[]'::jsonb;
