-- Apps not sandboxed when this runs may keep running without sandbox isolation, and switch it
-- on and off; every other app, and every app created later, runs isolated.
ALTER TABLE app ADD COLUMN IF NOT EXISTS sandbox_optional BOOLEAN NOT NULL DEFAULT false;

-- A policy without a boolean `sandbox` now reads as sandboxed, so the apps that rendered
-- unsandboxed until now state it.
UPDATE app SET sandbox_optional = true,
    policy = CASE WHEN jsonb_typeof(policy) = 'object'
        THEN jsonb_set(policy, '{sandbox}', 'false'::jsonb) ELSE policy END
WHERE (policy->'sandbox') IS DISTINCT FROM 'true'::jsonb;
