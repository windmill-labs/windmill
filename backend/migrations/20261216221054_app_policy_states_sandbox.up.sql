-- A policy without a boolean `sandbox` reads as sandboxed; state it, so that no reader has to
-- know that default. Every write from now on stores the value.
UPDATE app SET policy = jsonb_set(policy, '{sandbox}', 'true'::jsonb)
WHERE jsonb_typeof(policy) = 'object' AND jsonb_typeof(policy->'sandbox') IS DISTINCT FROM 'boolean';

UPDATE trashbin SET item_data = jsonb_set(item_data, '{row,policy,sandbox}', 'true'::jsonb)
WHERE item_kind = 'app'
    AND item_data->'row' ? 'sandbox_optional'
    AND jsonb_typeof(item_data->'row'->'policy') = 'object'
    AND jsonb_typeof(item_data->'row'->'policy'->'sandbox') IS DISTINCT FROM 'boolean';
