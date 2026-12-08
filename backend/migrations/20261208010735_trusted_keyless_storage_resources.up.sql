-- Lists in `trusted_keyless_storage_resources` every storage resource without credentials of its
-- own (as `uses_ambient_credentials` decides from its value) that members could use under the
-- rule the setting replaces: the resource, its latest version and its folder created by a current
-- admin of the workspace, and no member who is not an admin able to write it. Listing more would
-- grant access no superadmin chose. Merges into an existing value.
WITH admins AS (
    SELECT usr.workspace_id, usr.username FROM usr
    WHERE NOT usr.disabled AND (usr.is_admin OR EXISTS (
        SELECT 1 FROM password WHERE password.email = usr.email AND password.super_admin
    ))
), keyless AS (
    SELECT resource.workspace_id, resource.path, resource.created_by, resource.extra_perms
    FROM resource
    WHERE (resource.resource_type = 's3'
            AND COALESCE(resource.value->>'accessKey', '') IN ('', 'auto'))
        OR (resource.resource_type IN ('azure_blob', 'azure_workload_identity')
            AND COALESCE(resource.value->>'accessKey', '') = '')
        OR (resource.resource_type = 'gcloud_storage'
            AND COALESCE(resource.value->'serviceAccountKey', 'null'::jsonb)
                IN ('null'::jsonb, '{}'::jsonb))
), provisioned AS (
    SELECT k.* FROM keyless k
    WHERE EXISTS (
            SELECT 1 FROM admins a
            WHERE a.workspace_id = k.workspace_id AND a.username = k.created_by)
        AND EXISTS (
            SELECT 1 FROM (
                SELECT rv.created_by FROM resource_version rv
                WHERE rv.workspace_id = k.workspace_id AND rv.path = k.path
                ORDER BY rv.version DESC LIMIT 1
            ) latest
            JOIN admins a ON a.workspace_id = k.workspace_id AND a.username = latest.created_by)
        AND (split_part(k.path, '/', 1) <> 'f' OR EXISTS (
            SELECT 1 FROM folder
            JOIN admins a ON a.workspace_id = folder.workspace_id AND a.username = folder.created_by
            WHERE folder.workspace_id = k.workspace_id
                AND folder.name = split_part(k.path, '/', 2)))
), writers AS (
    SELECT p.workspace_id, p.path, e.key AS principal
    FROM provisioned p, jsonb_each(p.extra_perms) e WHERE e.value = 'true'::jsonb
    UNION
    SELECT p.workspace_id, p.path, e.key
    FROM provisioned p
    JOIN folder ON folder.workspace_id = p.workspace_id AND split_part(p.path, '/', 1) = 'f'
        AND folder.name = split_part(p.path, '/', 2)
    CROSS JOIN LATERAL jsonb_each(folder.extra_perms) e WHERE e.value = 'true'::jsonb
    UNION
    SELECT p.workspace_id, p.path, unnest(folder.owners)
    FROM provisioned p
    JOIN folder ON folder.workspace_id = p.workspace_id AND split_part(p.path, '/', 1) = 'f'
        AND folder.name = split_part(p.path, '/', 2)
    UNION
    SELECT p.workspace_id, p.path, split_part(p.path, '/', 1) || '/' || split_part(p.path, '/', 2)
    FROM provisioned p WHERE split_part(p.path, '/', 1) IN ('u', 'g')
), listed AS (
    SELECT p.workspace_id || ':' || p.path AS entry
    FROM provisioned p
    WHERE NOT EXISTS (
        SELECT 1 FROM usr
        WHERE usr.workspace_id = p.workspace_id AND NOT usr.is_admin
            AND ('u/' || usr.username IN (
                    SELECT w.principal FROM writers w
                    WHERE w.workspace_id = p.workspace_id AND w.path = p.path)
                OR EXISTS (
                    SELECT 1 FROM user_groups(p.workspace_id, usr.username, usr.email) g
                    WHERE 'g/' || g IN (
                        SELECT w.principal FROM writers w
                        WHERE w.workspace_id = p.workspace_id AND w.path = p.path))))
)
INSERT INTO global_settings (name, value)
SELECT 'trusted_keyless_storage_resources',
    jsonb_build_object('entries', jsonb_agg(DISTINCT entry ORDER BY entry))
FROM listed
HAVING count(*) > 0
ON CONFLICT (name) DO UPDATE SET
    value = jsonb_set(
        global_settings.value,
        '{entries}',
        (SELECT jsonb_agg(DISTINCT e ORDER BY e) FROM (
            SELECT jsonb_array_elements_text(
                CASE WHEN jsonb_typeof(global_settings.value->'entries') = 'array'
                    THEN global_settings.value->'entries' ELSE '[]'::jsonb END) AS e
            UNION
            SELECT jsonb_array_elements_text(EXCLUDED.value->'entries')
        ) merged)
    ),
    updated_at = now();
