-- The script version whose deploy wrote each macro row, and whether its deployer could publish
-- macros (a workspace admin or a member of wm_macros). Jobs load only rows where it holds, from
-- that version.
ALTER TABLE macro_definition
    ADD COLUMN provider_hash BIGINT,
    ADD COLUMN publisher_allowed BOOLEAN NOT NULL DEFAULT false;

-- Nothing records a deployer's role at deploy time, so existing rows go by their role now.
UPDATE macro_definition m
SET provider_hash = s.hash,
    publisher_allowed = EXISTS (
        SELECT 1 FROM usr u
        WHERE u.workspace_id = s.workspace_id
          AND u.username = s.created_by
          AND (u.is_admin
               OR EXISTS (SELECT 1 FROM password p WHERE p.email = u.email AND p.super_admin))
          AND NOT u.disabled
          -- a username freed and taken again names another account than the one that deployed
          AND u.created_at <= s.created_at
    )
FROM (
    SELECT DISTINCT ON (workspace_id, path) workspace_id, path, hash, created_by, created_at
    FROM script
    WHERE archived = false AND deleted = false
    ORDER BY workspace_id, path, created_at DESC
) s
WHERE s.workspace_id = m.workspace_id AND s.path = m.provider_path;

-- wm_macros is Windmill's own group from now on. One that existed before keeps its members,
-- owners and grants under a new group of an unused name, and wm_macros starts with no member, no
-- owner and no grant, so only an admin adds publishers and they inherit nothing.
DO $$
DECLARE
    ws TEXT;
    backup TEXT;
    n INT;
    tbl TEXT;
BEGIN
    FOR ws IN SELECT workspace_id FROM group_ WHERE name = 'wm_macros' LOOP
        backup := 'wm_macros_previous';
        n := 1;
        WHILE EXISTS (SELECT 1 FROM group_ WHERE workspace_id = ws AND name = backup)
              OR EXISTS (SELECT 1 FROM instance_group WHERE name = backup) LOOP
            n := n + 1;
            backup := 'wm_macros_previous_' || n;
        END LOOP;

        INSERT INTO group_ (workspace_id, name, summary, extra_perms)
        SELECT workspace_id, backup, summary, extra_perms
        FROM group_ WHERE workspace_id = ws AND name = 'wm_macros';

        UPDATE usr_to_group SET group_ = backup WHERE workspace_id = ws AND group_ = 'wm_macros';

        FOR tbl IN
            SELECT table_name FROM information_schema.columns
            WHERE table_schema = current_schema() AND column_name = 'extra_perms'
              AND data_type = 'jsonb'
        LOOP
            EXECUTE format(
                'UPDATE %I SET extra_perms = (extra_perms - ''g/wm_macros'')
                     || jsonb_build_object($2, extra_perms -> ''g/wm_macros'')
                 WHERE workspace_id = $1 AND extra_perms ? ''g/wm_macros''',
                tbl)
            USING ws, 'g/' || backup;
        END LOOP;

        UPDATE folder SET owners = array_replace(owners, 'g/wm_macros', 'g/' || backup)
        WHERE workspace_id = ws AND 'g/wm_macros' = ANY(owners);
    END LOOP;
END $$;

-- Archived workspaces too: unarchiving one keeps the group it finds.
UPDATE group_ SET extra_perms = '{}'::jsonb,
    summary = 'Members can publish DuckDB macro libraries to this workspace'
WHERE name = 'wm_macros';

INSERT INTO group_ (workspace_id, name, summary, extra_perms)
SELECT id, 'wm_macros', 'Members can publish DuckDB macro libraries to this workspace', '{}'::jsonb
FROM workspace
WHERE NOT deleted
ON CONFLICT (workspace_id, name) DO UPDATE SET summary = EXCLUDED.summary, extra_perms = '{}'::jsonb;
