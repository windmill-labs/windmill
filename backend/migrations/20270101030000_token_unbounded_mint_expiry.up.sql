-- A token allowed to mint tokens expiring later than itself, as a browser session may
-- (`minted_token_expiry_ceiling` in windmill-api-auth). Only a session sets it, when it creates
-- the token, and a token carrying it cannot pass it on. Existing tokens keep the ceiling.
ALTER TABLE token ADD COLUMN IF NOT EXISTS unbounded_mint_expiry BOOLEAN NOT NULL DEFAULT false;

-- The view as in 20261127105445_token_risk_view, with the flag as a risk: a leaked token
-- carrying it can mint one that survives its own expiry.
CREATE OR REPLACE VIEW token_risk AS
SELECT
    t.email,
    t.label,
    t.token_prefix,
    t.expiration,
    t.created_at,
    t.last_used_at,
    t.scopes,
    t.workspace_id,
    t.read_only,
    t.allowed_ips,
    r.admin,
    r.super_admin,
    m.self_managed,
    -- The flag is reported even on a self-managed token: nothing the system mints carries it, so
    -- on one it means a session gave a token borrowing a system label the power to outlive itself.
    CASE WHEN m.self_managed THEN array_remove(
        ARRAY[CASE WHEN t.unbounded_mint_expiry THEN 'unbounded_mint_expiry' END], NULL
    ) ELSE array_remove(ARRAY[
        -- Scopes or read-only mode narrow a token's rights; a job tag filter alone does not
        -- (windmill-api-auth/src/scopes.rs).
        CASE WHEN m.unrestricted AND r.super_admin THEN 'superadmin' END,
        CASE WHEN m.unrestricted AND NOT r.super_admin AND r.admin THEN 'admin' END,
        CASE WHEN t.workspace_id IS NULL THEN 'all_workspaces' END,
        CASE WHEN t.expiration IS NULL THEN 'never_expires' END,
        CASE WHEN t.last_used_at < now() - interval '90 days' THEN 'unused' END,
        CASE WHEN t.unbounded_mint_expiry THEN 'unbounded_mint_expiry' END
    ], NULL) END AS risks
FROM token t
LEFT JOIN (
    SELECT email, array_agg(workspace_id) AS admin_of
    FROM usr WHERE is_admin AND NOT disabled GROUP BY email
) a ON a.email = t.email
LEFT JOIN password p ON p.email = t.email
CROSS JOIN LATERAL (
    SELECT
        t.admin AND a.admin_of IS NOT NULL
            AND (t.workspace_id IS NULL OR t.workspace_id = ANY(a.admin_of)) AS admin,
        (t.super_admin OR t.label = 'session') IS TRUE AND COALESCE(p.super_admin, false)
            AS super_admin
) r
CROSS JOIN LATERAL (
    SELECT
        -- A job token, or a label only the server can mint (`is_server_minted_label`).
        (t.job IS NOT NULL
            OR t.label IN ('session', 'guest_session', 'ephemeral-script')
            OR starts_with(t.label, 'ephemeral-webhook-')
            OR starts_with(t.label, 'ephemeral-script-end-user-')
            OR starts_with(t.label, 'mcp-oauth-')
            -- `tokens/create` accepts these labels too, so only a lifetime as short as the
            -- system's own (72h for the editor's language server at most, plus a day for the
            -- browser's clock, which sets it) proves the token is one of those rather than a
            -- long-lived token borrowing the label.
            OR ((t.label = 'debugger-token'
                    OR lower(t.label) LIKE 'ephemeral%'
                    OR starts_with(t.label, 'embed_app:')
                    OR starts_with(t.label, 'sdk_app:')
                    OR starts_with(t.label, 'impersonation:'))
                AND t.expiration <= t.created_at + interval '4 days')) IS TRUE AS self_managed,
        NOT t.read_only
            AND NOT EXISTS (SELECT 1 FROM unnest(t.scopes) s WHERE NOT starts_with(s, 'if_jobs:filter_tags:'))
            AS unrestricted
) m;
