-- Create mcp_toolset table for user-defined MCP runnable toolsets
CREATE TABLE mcp_toolset (
    path            VARCHAR(255) NOT NULL,
    workspace_id    VARCHAR(50) NOT NULL,
    summary         VARCHAR(512),
    instructions    TEXT,
    scripts         TEXT[] NOT NULL DEFAULT '{}',
    flows           TEXT[] NOT NULL DEFAULT '{}',
    enabled         BOOLEAN NOT NULL DEFAULT true,
    edited_by       VARCHAR(50) NOT NULL,
    email           VARCHAR(255) NOT NULL,
    edited_at       TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    extra_perms     JSONB NOT NULL DEFAULT '{}',
    PRIMARY KEY (path, workspace_id)
);

GRANT ALL ON mcp_toolset TO windmill_user;
GRANT ALL ON mcp_toolset TO windmill_admin;

ALTER TABLE mcp_toolset ENABLE ROW LEVEL SECURITY;

CREATE POLICY admin_policy ON mcp_toolset FOR ALL TO windmill_admin USING (true);

CREATE POLICY see_folder_extra_perms_user_select ON mcp_toolset FOR SELECT TO windmill_user
USING (SPLIT_PART(mcp_toolset.path, '/', 1) = 'f' AND SPLIT_PART(mcp_toolset.path, '/', 2) = any(regexp_split_to_array(current_setting('session.folders_read'), ',')::text[]));
CREATE POLICY see_folder_extra_perms_user_insert ON mcp_toolset FOR INSERT TO windmill_user
WITH CHECK (SPLIT_PART(mcp_toolset.path, '/', 1) = 'f' AND SPLIT_PART(mcp_toolset.path, '/', 2) = any(regexp_split_to_array(current_setting('session.folders_write'), ',')::text[]));
CREATE POLICY see_folder_extra_perms_user_update ON mcp_toolset FOR UPDATE TO windmill_user
USING (SPLIT_PART(mcp_toolset.path, '/', 1) = 'f' AND SPLIT_PART(mcp_toolset.path, '/', 2) = any(regexp_split_to_array(current_setting('session.folders_write'), ',')::text[]));
CREATE POLICY see_folder_extra_perms_user_delete ON mcp_toolset FOR DELETE TO windmill_user
USING (SPLIT_PART(mcp_toolset.path, '/', 1) = 'f' AND SPLIT_PART(mcp_toolset.path, '/', 2) = any(regexp_split_to_array(current_setting('session.folders_write'), ',')::text[]));

CREATE POLICY see_own ON mcp_toolset FOR ALL TO windmill_user
USING (SPLIT_PART(mcp_toolset.path, '/', 1) = 'u' AND SPLIT_PART(mcp_toolset.path, '/', 2) = current_setting('session.user'));
CREATE POLICY see_member ON mcp_toolset FOR ALL TO windmill_user
USING (SPLIT_PART(mcp_toolset.path, '/', 1) = 'g' AND SPLIT_PART(mcp_toolset.path, '/', 2) = any(regexp_split_to_array(current_setting('session.groups'), ',')::text[]));

CREATE POLICY see_extra_perms_user_select ON mcp_toolset FOR SELECT TO windmill_user
USING (extra_perms ? CONCAT('u/', current_setting('session.user')));
CREATE POLICY see_extra_perms_user_insert ON mcp_toolset FOR INSERT TO windmill_user
WITH CHECK ((extra_perms ->> CONCAT('u/', current_setting('session.user')))::boolean);
CREATE POLICY see_extra_perms_user_update ON mcp_toolset FOR UPDATE TO windmill_user
USING ((extra_perms ->> CONCAT('u/', current_setting('session.user')))::boolean);
CREATE POLICY see_extra_perms_user_delete ON mcp_toolset FOR DELETE TO windmill_user
USING ((extra_perms ->> CONCAT('u/', current_setting('session.user')))::boolean);

CREATE POLICY see_extra_perms_groups_select ON mcp_toolset FOR SELECT TO windmill_user
USING (extra_perms ?| regexp_split_to_array(current_setting('session.pgroups'), ',')::text[]);
CREATE POLICY see_extra_perms_groups_insert ON mcp_toolset FOR INSERT TO windmill_user
WITH CHECK (exists(
    SELECT key, value FROM jsonb_each_text(extra_perms)
    WHERE SPLIT_PART(key, '/', 1) = 'g' AND key = ANY(regexp_split_to_array(current_setting('session.pgroups'), ',')::text[])
    AND value::boolean));
CREATE POLICY see_extra_perms_groups_update ON mcp_toolset FOR UPDATE TO windmill_user
USING (exists(
    SELECT key, value FROM jsonb_each_text(extra_perms)
    WHERE SPLIT_PART(key, '/', 1) = 'g' AND key = ANY(regexp_split_to_array(current_setting('session.pgroups'), ',')::text[])
    AND value::boolean));
CREATE POLICY see_extra_perms_groups_delete ON mcp_toolset FOR DELETE TO windmill_user
USING (exists(
    SELECT key, value FROM jsonb_each_text(extra_perms)
    WHERE SPLIT_PART(key, '/', 1) = 'g' AND key = ANY(regexp_split_to_array(current_setting('session.pgroups'), ',')::text[])
    AND value::boolean));
