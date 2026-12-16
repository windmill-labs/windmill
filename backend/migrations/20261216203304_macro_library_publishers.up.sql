-- The script version whose deploy wrote each macro row, and whether its deployer could publish
-- macros (a workspace admin or a member of wm_macros). Jobs load only rows where it holds, from
-- that version.
ALTER TABLE macro_definition
    ADD COLUMN provider_hash BIGINT,
    ADD COLUMN publisher_allowed BOOLEAN NOT NULL DEFAULT false;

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

-- wm_macros is Windmill's own group from now on. One a member created earlier keeps its members
-- and owners under wm_macros_previous, and wm_macros starts empty with no owner, so only an admin
-- adds publishers.
INSERT INTO group_ (workspace_id, name, summary, extra_perms)
SELECT workspace_id, 'wm_macros_previous', summary, extra_perms
FROM group_ g
WHERE name = 'wm_macros'
  AND (extra_perms <> '{}'::jsonb
       OR EXISTS (SELECT 1 FROM usr_to_group ug WHERE ug.workspace_id = g.workspace_id AND ug.group_ = 'wm_macros'))
ON CONFLICT DO NOTHING;

INSERT INTO usr_to_group (workspace_id, group_, usr)
SELECT workspace_id, 'wm_macros_previous', usr
FROM usr_to_group
WHERE group_ = 'wm_macros'
ON CONFLICT DO NOTHING;

DELETE FROM usr_to_group WHERE group_ = 'wm_macros';

-- Archived workspaces too: unarchiving one keeps the group it finds.
UPDATE group_ SET extra_perms = '{}'::jsonb,
    summary = 'Members can publish DuckDB macro libraries to this workspace'
WHERE name = 'wm_macros';

INSERT INTO group_ (workspace_id, name, summary, extra_perms)
SELECT id, 'wm_macros', 'Members can publish DuckDB macro libraries to this workspace', '{}'::jsonb
FROM workspace
WHERE NOT deleted
ON CONFLICT (workspace_id, name) DO UPDATE SET summary = EXCLUDED.summary, extra_perms = '{}'::jsonb;
