-- Whether the token an MCP sign-in mints carries its owner's workspace admin rights. Existing
-- codes and refresh tokens were approved when every one did, so they keep them.
ALTER TABLE mcp_oauth_server_code ADD COLUMN IF NOT EXISTS admin BOOLEAN NOT NULL DEFAULT true;
ALTER TABLE mcp_oauth_refresh_token ADD COLUMN IF NOT EXISTS admin BOOLEAN NOT NULL DEFAULT true;
