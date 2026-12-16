-- Every app that existed when `20261216204638_app_sandbox_optional` ran may switch isolation on
-- and off, a sandboxed one included. An app existed then if one of its versions was written
-- before that migration was applied: forks, renames and restores keep version timestamps, a
-- new app or a first import into a workspace writes new ones. Applied in the same run as that
-- migration, the cutoff is this run, and every app present is marked. The app row keeps no
-- creation time, so an app whose every earlier version was pruned in between stays held.
WITH cutoff AS (
    SELECT COALESCE(
        (SELECT installed_on FROM _sqlx_migrations WHERE version = 20261216204638),
        now()
    ) AS at
)
UPDATE app SET sandbox_optional = true
FROM cutoff
WHERE NOT app.sandbox_optional
    AND EXISTS (
        SELECT 1 FROM app_version v WHERE v.app_id = app.id AND v.created_at < cutoff.at
    );

-- The same for an app in the trash; one trashed before the column existed has no key, and is
-- marked when restored.
WITH cutoff AS (
    SELECT COALESCE(
        (SELECT installed_on FROM _sqlx_migrations WHERE version = 20261216204638),
        now()
    ) AS at
)
UPDATE trashbin SET item_data = jsonb_set(item_data, '{row,sandbox_optional}', 'true'::jsonb)
FROM cutoff
WHERE trashbin.item_kind = 'app'
    AND trashbin.item_data->'row'->'sandbox_optional' = 'false'::jsonb
    AND EXISTS (
        SELECT 1 FROM jsonb_array_elements(
            CASE WHEN jsonb_typeof(trashbin.item_data->'app_versions') = 'array'
                THEN trashbin.item_data->'app_versions' ELSE '[]'::jsonb END
        ) v
        WHERE (v->>'created_at')::timestamptz < cutoff.at
    );

-- A policy without a boolean `sandbox` reads as sandboxed; state it, so that no reader has to
-- know that default. Every write from now on stores the value.
UPDATE app SET policy = jsonb_set(policy, '{sandbox}', 'true'::jsonb)
WHERE jsonb_typeof(policy) = 'object' AND jsonb_typeof(policy->'sandbox') IS DISTINCT FROM 'boolean';

UPDATE trashbin SET item_data = jsonb_set(item_data, '{row,policy,sandbox}', 'true'::jsonb)
WHERE item_kind = 'app'
    AND item_data->'row' ? 'sandbox_optional'
    AND jsonb_typeof(item_data->'row'->'policy') = 'object'
    AND jsonb_typeof(item_data->'row'->'policy'->'sandbox') IS DISTINCT FROM 'boolean';
