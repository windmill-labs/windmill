-- Cached results (`cache` resources under `g/results/`) are read and written by the workers on
-- their own connection; no group membership reaches them.
DROP POLICY IF EXISTS see_member ON resource;
CREATE POLICY see_member ON resource FOR ALL TO windmill_user
USING (
    SPLIT_PART(resource.path, '/', 1) = 'g'
    AND SPLIT_PART(resource.path, '/', 2) = ANY((SELECT regexp_split_to_array(current_setting('session.groups'), ','))::text[])
    AND resource.resource_type <> 'cache'
);

UPDATE resource SET extra_perms = '{}'::jsonb
WHERE resource_type = 'cache' AND extra_perms <> '{}'::jsonb;

-- Entries that members of a group or instance group of that name could have written.
DELETE FROM resource r
WHERE r.resource_type = 'cache'
  AND r.path LIKE 'g/results/%'
  AND (
    EXISTS (SELECT 1 FROM group_ g WHERE g.workspace_id = r.workspace_id AND g.name = 'results')
    OR EXISTS (SELECT 1 FROM instance_group ig WHERE ig.name = 'results')
  );
