-- Whether the token an MCP sign-in mints carries its owner's workspace admin rights. Every insert
-- names it; the default covers only rows written before it existed, approved when every sign-in
-- carried admin rights, and servers that predate it during an upgrade, which must keep minting
-- admin-capable tokens. Flip it to false once no such server can be running.
ALTER TABLE mcp_oauth_server_code ADD COLUMN IF NOT EXISTS admin BOOLEAN NOT NULL DEFAULT true;
ALTER TABLE mcp_oauth_refresh_token ADD COLUMN IF NOT EXISTS admin BOOLEAN NOT NULL DEFAULT true;
