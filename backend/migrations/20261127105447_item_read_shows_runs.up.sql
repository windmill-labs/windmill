-- Read access to a script or flow shared item by item (its extra_perms) shows that item's runs,
-- as read access to its folder already does.

-- The `<kind>:<workspace>:<path>` keys of the scripts and flows shared with the session's user
-- or one of their groups. The kind is part of the key because a script and a flow can share a
-- path, each with its own sharing. SECURITY DEFINER: run as windmill_user, the row policies of
-- script and flow would apply inside, and their non-leakproof jsonb checks keep the extra_perms
-- GIN indexes from being used.
-- session.workspace, set by a caller that reads one workspace, only saves time: without it the
-- shares of every workspace the username exists in are gathered, which grows with the instance.
-- Either way a key names its workspace, so it only ever matches that workspace's runs.
CREATE FUNCTION shared_runnable_keys() RETURNS jsonb
    LANGUAGE plpgsql STABLE SECURITY DEFINER
AS $$
DECLARE
    me text := current_setting('session.user');
    ws text := nullif(current_setting('session.workspace', true), '');
    keys text[] := array_append(regexp_split_to_array(current_setting('session.pgroups'), ','), concat('u/', me));
BEGIN
    IF ws IS NOT NULL THEN
        RETURN (
            SELECT coalesce(jsonb_object_agg(shared.key, true), '{}'::jsonb)
            FROM (
                SELECT 'script:' || s.workspace_id || ':' || s.path AS key
                FROM script s
                WHERE s.workspace_id = ws AND s.extra_perms ?| keys AND NOT s.archived AND NOT s.deleted
                UNION
                SELECT 'flow:' || f.workspace_id || ':' || f.path
                FROM flow f
                WHERE f.workspace_id = ws AND f.extra_perms ?| keys AND NOT f.archived
            ) shared);
    END IF;
    RETURN (
        SELECT coalesce(jsonb_object_agg(shared.key, true), '{}'::jsonb)
        FROM (
            SELECT 'script:' || s.workspace_id || ':' || s.path AS key
            FROM script s
            WHERE s.extra_perms ?| keys AND NOT s.archived AND NOT s.deleted
              AND EXISTS (SELECT 1 FROM usr WHERE usr.workspace_id = s.workspace_id AND usr.username = me)
            UNION
            SELECT 'flow:' || f.workspace_id || ':' || f.path
            FROM flow f
            WHERE f.extra_perms ?| keys AND NOT f.archived
              AND EXISTS (SELECT 1 FROM usr WHERE usr.workspace_id = f.workspace_id AND usr.username = me)
        ) shared);
END
$$;

-- As in 20261124193322: the migration's schema (not `public` under PG_SCHEMA) then pg_temp, and
-- no default PUBLIC grant.
DO
$do$
BEGIN
    EXECUTE format('ALTER FUNCTION shared_runnable_keys() SET search_path = %I, pg_temp', current_schema());
END
$do$;
REVOKE EXECUTE ON FUNCTION shared_runnable_keys() FROM PUBLIC;
GRANT EXECUTE ON FUNCTION shared_runnable_keys() TO windmill_user, windmill_admin;

-- The keys are gathered once per statement and each row is a key lookup. Do not turn this into
-- `runnable_path = ANY (array)`: that compares every scanned row against the whole list, and a
-- user whose shared items rarely run makes the runs list scan the whole table (22 s at 1,000
-- shared items on 3M jobs, against 1.4 s with the lookup).
-- Only runs of the script or flow itself match: other kinds get no key, among them
-- `singlestepflow`, whose runnable_path may name either a script or a flow. SELECT only: it
-- grants reading, and a FOR ALL policy would also be checked on every job a member pushes.
CREATE POLICY see_item_extra_perms ON v2_job
    AS PERMISSIVE
    FOR SELECT
    TO windmill_user
    USING (
        visible_to_owner IS TRUE
        AND (SELECT shared_runnable_keys()) ?
            (CASE kind WHEN 'script' THEN 'script:' WHEN 'flow' THEN 'flow:' END
             || workspace_id || ':' || runnable_path)
    );
