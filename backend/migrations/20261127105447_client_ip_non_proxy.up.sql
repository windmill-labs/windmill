-- Addresses Windmill's own workers and debugger reach the server from. A job runs there, so while
-- TRUSTED_PROXIES is unset its forwarding headers are never believed even though the address is
-- private. Rows a process stops refreshing expire.
CREATE TABLE IF NOT EXISTS client_ip_non_proxy (
    ip TEXT PRIMARY KEY,
    seen_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    -- When the current unbroken run of refreshes began: how long every server has seen it.
    registered_at TIMESTAMPTZ NOT NULL DEFAULT now()
);

GRANT ALL ON client_ip_non_proxy TO windmill_user;
GRANT ALL ON client_ip_non_proxy TO windmill_admin;
