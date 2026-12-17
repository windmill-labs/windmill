-- Static websites are served on the instance's own origin only when this setting is on.
-- Instances that already serve one keep doing so, and their superadmins are told where to
-- change it.
INSERT INTO global_settings (name, value)
SELECT 'static_websites_on_instance_origin', 'true'::jsonb
WHERE EXISTS (
    SELECT 1 FROM http_trigger
    WHERE is_static_website AND static_asset_config IS NOT NULL
)
ON CONFLICT (name) DO NOTHING;

INSERT INTO alerts (alert_type, message, acknowledged, acknowledged_workspace)
SELECT
    'critical_error',
    'HTTP routes serving a static website keep running as pages of this instance''s own address, '
    || 'where their scripts act with the session of whoever opens them. New instances serve them '
    || 'in a sandbox instead. To do the same here, turn off "Static websites on the instance '
    || 'address" in the instance settings (Core). While it is on, anyone who can write to the '
    || 'folder a website serves can run scripts as its signed-in visitors.',
    false,
    false
WHERE EXISTS (
    SELECT 1 FROM http_trigger
    WHERE is_static_website AND static_asset_config IS NOT NULL
);
