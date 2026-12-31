//! A role that cannot run is offered no run tool over MCP, and a run it calls stays refused:
//! through a token scoped to a selection of scripts, and through a full session token.
#![cfg(feature = "mcp")]

use serde_json::{json, Value};
use sqlx::{Pool, Postgres};
use windmill_test_utils::*;

/// The roles of `test-workspace` are cached per process, so tests setting them take turns.
static ROLES: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

async fn mcp(
    port: u16,
    path: &str,
    token: &str,
    method: &str,
    params: Value,
) -> anyhow::Result<Value> {
    let body = reqwest::Client::new()
        .post(format!("http://localhost:{port}{path}"))
        .bearer_auth(token)
        .header("accept", "application/json, text/event-stream")
        .header("mcp-protocol-version", "2025-06-18")
        .json(&json!({"jsonrpc": "2.0", "id": 1, "method": method, "params": params}))
        .send()
        .await?
        .text()
        .await?;
    let data = body
        .lines()
        .find_map(|l| l.strip_prefix("data: "))
        .unwrap_or(&body);
    Ok(serde_json::from_str(data)?)
}

#[sqlx::test(fixtures("base"))]
async fn test_view_only_role_lists_no_runnable_tools(db: Pool<Postgres>) -> anyhow::Result<()> {
    let _roles = ROLES.lock().await;
    initialize_tracing().await;
    sqlx::raw_sql(
        "INSERT INTO script (workspace_id, created_by, content, schema, summary, description, path, hash, language, lock)
         VALUES ('test-workspace', 'test-user-3', 'export function main() { return 1 }', '{}', '', '', 'u/test-user-3/hello', 7788201, 'bun', '');
         INSERT INTO token (token_hash, token_prefix, email, label, super_admin, scopes, workspace_id)
         VALUES (encode(sha256('SCOPED_MCP_TOKEN'::bytea), 'hex'), 'SCOPED_MCP', 'test3@windmill.dev', 'mcp', false,
                 ARRAY['mcp:scripts:u/test-user-3/hello'], 'test-workspace'),
                (encode(sha256('ADMIN_MCP_TOKEN'::bytea), 'hex'), 'ADMIN_MCP_', 'test@windmill.dev', 'mcp', false,
                 ARRAY['mcp:scripts:u/test-user-3/hello'], 'test-workspace'),
                (encode(sha256('FULL_MCP_TOKEN'::bytea), 'hex'), 'FULL_MCP_T', 'test3@windmill.dev', 'mcp', false,
                 ARRAY['mcp:all'], 'test-workspace'),
                (encode(sha256('ADMIN_FULL_MCP_TOKEN'::bytea), 'hex'), 'ADMIN_FULL', 'test@windmill.dev', 'mcp', false,
                 ARRAY['mcp:all'], 'test-workspace');
         UPDATE workspace_settings SET role_overrides = '{\"developer\": {\"capabilities\": {\"run\": false}}}'
         WHERE workspace_id = 'test-workspace';",
    )
    .execute(&db)
    .await?;
    windmill_common::roles::invalidate_workspace_roles_cache("test-workspace");

    let server = ApiServer::start_mcp(db.clone()).await?;
    let port = server.addr.port();
    const SELECTION: &str = "/api/mcp/w/test-workspace/mcp";
    const SESSION: &str = "/api/mcp";

    let admin = mcp(port, SELECTION, "ADMIN_MCP_TOKEN", "tools/list", json!({})).await?;
    assert!(
        admin["result"]["tools"]
            .as_array()
            .is_some_and(|t| t.iter().any(|t| t["name"] == "hello")),
        "a role that can run must still list the tool: {admin}"
    );

    let list = mcp(port, SELECTION, "SCOPED_MCP_TOKEN", "tools/list", json!({})).await?;
    let tools = list["result"]["tools"]
        .as_array()
        .unwrap_or_else(|| panic!("no tools in {list}"));
    assert!(
        tools.is_empty(),
        "view-only role must list no run tool: {list}"
    );

    let call = mcp(
        port,
        SELECTION,
        "SCOPED_MCP_TOKEN",
        "tools/call",
        json!({"name": "hello", "arguments": {}}),
    )
    .await?;
    let msg = call["error"]["message"].as_str().unwrap_or_default();
    assert!(
        msg.contains("Your role cannot run"),
        "call must stay refused: {call}"
    );

    let names = |list: &Value| -> Vec<String> {
        list["result"]["tools"]
            .as_array()
            .unwrap_or_else(|| panic!("no tools in {list}"))
            .iter()
            .filter_map(|t| t["name"].as_str().map(str::to_string))
            .collect()
    };
    let admin = names(
        &mcp(
            port,
            SESSION,
            "ADMIN_FULL_MCP_TOKEN",
            "tools/list",
            json!({}),
        )
        .await?,
    );
    assert!(admin.iter().any(|n| n == "run_script"), "{admin:?}");

    let session = names(&mcp(port, SESSION, "FULL_MCP_TOKEN", "tools/list", json!({})).await?);
    assert!(
        session.iter().any(|n| n == "list_workspace_items")
            && !session
                .iter()
                .any(|n| n.starts_with("run_") || n.starts_with("test_run_")),
        "view-only role must get the read-only toolset: {session:?}"
    );

    let init = mcp(
        port,
        SESSION,
        "FULL_MCP_TOKEN",
        "initialize",
        json!({"protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": {"name": "t", "version": "0"}}),
    )
    .await?;
    let instructions = init["result"]["instructions"].as_str().unwrap_or_default();
    assert!(
        instructions.contains("This connection is read-only"),
        "view-only role must read the read_only instructions: {init}"
    );

    let run = mcp(
        port,
        SESSION,
        "FULL_MCP_TOKEN",
        "tools/call",
        json!({"name": "run_script", "arguments": {"workspace_id": "test-workspace", "path": "u/test-user-3/hello", "args": {}}}),
    )
    .await?;
    let msg = run["error"]["message"].as_str().unwrap_or_default();
    assert!(
        msg.contains("in workspace test-workspace this session can only read"),
        "run must stay refused: {run}"
    );
    Ok(())
}

/// A role's MCP setting leaves defined MCP servers to their sharing, and a role that cannot run
/// still runs nothing through one.
#[sqlx::test(fixtures("base"))]
async fn test_role_mcp_setting_leaves_mcp_servers_to_their_sharing(
    db: Pool<Postgres>,
) -> anyhow::Result<()> {
    let _roles = ROLES.lock().await;
    initialize_tracing().await;
    sqlx::raw_sql(
        "INSERT INTO script (workspace_id, created_by, content, schema, summary, description, path, hash, language, lock)
         VALUES ('test-workspace', 'test-user-3', 'export function main() { return 1 }', '{}', '', '', 'u/test-user-3/hello', 7788202, 'bun', '');
         INSERT INTO mcp_toolset (workspace_id, path, scripts, flows, enabled, edited_by, email)
         VALUES ('test-workspace', 'u/test-user-3/mine', ARRAY['u/test-user-3/hello'], '{}', true, 'test-user-3', 'test3@windmill.dev'),
                ('test-workspace', 'u/test-user-2/theirs', ARRAY['u/test-user-3/hello'], '{}', true, 'test-user-2', 'test2@windmill.dev');
         INSERT INTO token (token_hash, token_prefix, email, label, super_admin, scopes, workspace_id)
         VALUES (encode(sha256('SERVER_MCP_TOKEN'::bytea), 'hex'), 'SERVER_MCP', 'test3@windmill.dev', 'mcp', false,
                 ARRAY['mcp:toolset:u/test-user-3/mine', 'mcp:toolset:u/test-user-2/theirs'], 'test-workspace'),
                (encode(sha256('VIEWER_MCP_TOKEN'::bytea), 'hex'), 'VIEWER_MCP', 'test3@windmill.dev', 'mcp', false,
                 ARRAY['mcp:toolset:u/test-user-3/mine'], 'test-workspace'),
                (encode(sha256('SELECTION_MCP_TOKEN'::bytea), 'hex'), 'SELECTION_', 'test3@windmill.dev', 'mcp', false,
                 ARRAY['mcp:scripts:u/test-user-3/hello'], 'test-workspace');",
    )
    .execute(&db)
    .await?;
    let server = ApiServer::start_mcp(db.clone()).await?;
    let port = server.addr.port();
    const SERVER: &str = "/api/mcp/w/test-workspace/mcp/u/test-user-3/mine";

    let set_role = |role: Value| {
        let db = db.clone();
        async move {
            sqlx::query("UPDATE workspace_settings SET role_overrides = $1 WHERE workspace_id = 'test-workspace'")
                .bind(json!({ "developer": role }))
                .execute(&db)
                .await?;
            windmill_common::roles::invalidate_workspace_roles_cache("test-workspace");
            anyhow::Ok(())
        }
    };
    let lists_hello = |list: &Value| {
        list["result"]["tools"]
            .as_array()
            .is_some_and(|t| t.iter().any(|t| t["name"] == "hello"))
    };
    // No tool has this name, so a call that is let through fails on the name and starts no job.
    let call = json!({"name": "nope", "arguments": {}});

    for access in ["off", "read_only"] {
        set_role(json!({"mcp": {"access": access}})).await?;
        let list = mcp(port, SERVER, "SERVER_MCP_TOKEN", "tools/list", json!({})).await?;
        assert!(lists_hello(&list), "{access}: {list}");
        let through = mcp(port, SERVER, "SERVER_MCP_TOKEN", "tools/call", call.clone()).await?;
        let refused = mcp(
            port,
            "/api/mcp/w/test-workspace/mcp",
            "SELECTION_MCP_TOKEN",
            "tools/call",
            call.clone(),
        )
        .await?;
        assert!(refused["error"].is_object(), "{access}: {refused}");
        assert_ne!(
            through["error"]["message"], refused["error"]["message"],
            "{access}: the role's limit must refuse a selection, not a server"
        );
    }

    let unshared = reqwest::Client::new()
        .post(format!(
            "http://localhost:{port}/api/mcp/w/test-workspace/mcp/u/test-user-2/theirs"
        ))
        .bearer_auth("SERVER_MCP_TOKEN")
        .header("accept", "application/json, text/event-stream")
        .json(&json!({"jsonrpc": "2.0", "id": 1, "method": "tools/list", "params": {}}))
        .send()
        .await?;
    assert_eq!(unshared.status(), 404);

    // A token of its own: whether a role is restricted is cached with the authenticated token.
    set_role(json!({"capabilities": {"run": false}})).await?;
    let list = mcp(port, SERVER, "VIEWER_MCP_TOKEN", "tools/list", json!({})).await?;
    assert!(!lists_hello(&list), "{list}");
    let run = mcp(
        port,
        SERVER,
        "VIEWER_MCP_TOKEN",
        "tools/call",
        json!({"name": "hello", "arguments": {}}),
    )
    .await?;
    assert!(
        run["error"]["message"]
            .as_str()
            .is_some_and(|m| m.contains("Your role cannot run")),
        "{run}"
    );
    Ok(())
}
