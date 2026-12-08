-- Lists in `trusted_keyless_storage_resources` every storage resource without credentials of its
-- own (as `uses_ambient_credentials` decides from its value) that a current admin of its workspace
-- created, so members keep the access to it they have today. Merges into an existing value.
WITH admins AS (
    SELECT usr.workspace_id, usr.username FROM usr
    WHERE NOT usr.disabled AND (usr.is_admin OR EXISTS (
        SELECT 1 FROM password WHERE password.email = usr.email AND password.super_admin
    ))
), listed AS (
    SELECT DISTINCT resource.workspace_id || ':' || resource.path AS entry
    FROM resource
    JOIN admins
        ON admins.workspace_id = resource.workspace_id AND admins.username = resource.created_by
    WHERE (resource.resource_type = 's3'
            AND COALESCE(resource.value->>'accessKey', '') IN ('', 'auto'))
        OR (resource.resource_type IN ('azure_blob', 'azure_workload_identity')
            AND COALESCE(resource.value->>'accessKey', '') = '')
        OR (resource.resource_type = 'gcloud_storage'
            AND COALESCE(resource.value->'serviceAccountKey', 'null'::jsonb)
                IN ('null'::jsonb, '{}'::jsonb))
)
INSERT INTO global_settings (name, value)
SELECT 'trusted_keyless_storage_resources',
    jsonb_build_object('entries', jsonb_agg(entry ORDER BY entry))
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
