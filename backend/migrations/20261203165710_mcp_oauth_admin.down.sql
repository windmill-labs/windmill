-- A server without the column mints every sign-in with admin rights, which would hand them to
-- the ones approved without. Locked so none is approved between the deletes and the drops.
LOCK TABLE mcp_oauth_server_code, mcp_oauth_refresh_token IN EXCLUSIVE MODE;
DELETE FROM mcp_oauth_server_code WHERE NOT admin;
DELETE FROM mcp_oauth_refresh_token WHERE NOT admin;
ALTER TABLE mcp_oauth_refresh_token DROP COLUMN IF EXISTS admin;
ALTER TABLE mcp_oauth_server_code DROP COLUMN IF EXISTS admin;
