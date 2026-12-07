//! A role's MCP setting is a maximum for every connection of its members, whatever their token
//! grants and whichever MCP URL they use, and an MCP token reaches nothing but MCP.
//! Community too: a workspace sets it on its override of a default role.
#![cfg(feature = "mcp")]

use serde_json::{json, Value};
use sqlx::{Pool, Postgres};
use windmill_test_utils::*;

async fn mcp(port: u16, path: &str, token: &str, method: &str, params: Value) -> Value {
    let body = reqwest::Client::new()
        .post(format!("http://localhost:{port}{path}"))
        .bearer_auth(token)
        .header("accept", "application/json, text/event-stream")
        .header("mcp-protocol-version", "2025-06-18")
        .json(&json!({"jsonrpc": "2.0", "id": 1, "method": method, "params": params}))
        .send()
        .await
        .unwrap()
        .text()
        .await
        .unwrap();
    let data = body
        .lines()
        .find_map(|l| l.strip_prefix("data: "))
        .unwrap_or(&body);
    serde_json::from_str(data).unwrap_or(Value::Null)
}

async fn tools(port: u16, path: &str, token: &str) -> Vec<String> {
    let list = mcp(port, path, token, "tools/list", json!({})).await;
    list["result"]["tools"]
        .as_array()
        .unwrap_or_else(|| panic!("no tools in {list}"))
        .iter()
        .filter_map(|t| t["name"].as_str().map(str::to_string))
        .collect()
}

async fn set_access(db: &Pool<Postgres>, mcp: Value) {
    sqlx::query(
        "UPDATE workspace_settings SET role_overrides = $1 WHERE workspace_id = 'test-workspace'",
    )
    .bind(json!({"developer": {"mcp": mcp}}))
    .execute(db)
    .await
    .unwrap();
    windmill_common::roles::invalidate_workspace_roles_cache("test-workspace");
}

const WORKSPACE: &str = "/api/mcp/w/test-workspace/mcp";
const DEFAULT: &str = "/api/mcp";
const GATEWAY: &str = "/api/mcp/gateway";

async fn token(db: &Pool<Postgres>, name: &str, email: &str, scopes: &[&str], bound: bool) {
    sqlx::query(
        "INSERT INTO token (token_hash, token_prefix, email, label, super_admin, scopes, workspace_id)
         VALUES (encode(sha256($1::text::bytea), 'hex'), left($1::text, 10), $2, 'mcp', false, $3, $4)",
    )
    .bind(name)
    .bind(email)
    .bind(scopes.iter().map(|s| s.to_string()).collect::<Vec<_>>())
    .bind(bound.then_some("test-workspace"))
    .execute(db)
    .await
    .unwrap();
}

#[sqlx::test(fixtures("base"))]
async fn role_setting_caps_every_token(db: Pool<Postgres>) -> anyhow::Result<()> {
    initialize_tracing().await;
    sqlx::raw_sql(
        "INSERT INTO script (workspace_id, created_by, content, schema, summary, description, path, hash, language, lock) VALUES
            ('test-workspace', 'test-user', 'export function main() { return 1 }', '{}', '', '', 'u/test-user/in_set', 7788401, 'bun', ''),
            ('test-workspace', 'test-user', 'export function main() { return 1 }', '{}', '', '', 'u/test-user/outside', 7788402, 'bun', '');",
    )
    .execute(&db)
    .await?;
    // test-user is a workspace admin: the setting of the role they hold applies to them too.
    let admin = "test@windmill.dev";
    token(&db, "ROLEPLAIN_TOKEN", admin, &["mcp:all"], true).await;
    token(
        &db,
        "ROLESESS_TOKEN",
        admin,
        &["mcp:all", "mcp:session"],
        true,
    )
    .await;
    token(&db, "ROLEUNBOUND_TOKEN", admin, &["mcp:all"], false).await;
    token(
        &db,
        "ROLEREAD_TOKEN",
        admin,
        &["mcp:all", "mcp:read_only"],
        true,
    )
    .await;
    token(
        &db,
        "ROLERUN_TOKEN",
        admin,
        &["mcp:all", "mcp:read_run"],
        true,
    )
    .await;
    token(
        &db,
        "ROLESEL_TOKEN",
        admin,
        &["mcp:scripts:u/test-user/outside"],
        true,
    )
    .await;

    let server = ApiServer::start_mcp(db.clone()).await?;
    let port = server.addr.port();
    let has = |tools: &[String], name: &str| tools.iter().any(|t| t == name);

    let before = tools(port, WORKSPACE, "ROLEPLAIN_TOKEN").await;
    assert!(has(&before, "listJobs"), "unconfigured: {before:?}");
    assert!(has(
        &tools(port, WORKSPACE, "ROLESEL_TOKEN").await,
        "outside"
    ));

    set_access(
        &db,
        json!({"access": "runnables", "scripts": ["u/test-user/in_set"]}),
    )
    .await;
    for t in ["ROLEPLAIN_TOKEN", "ROLESESS_TOKEN", "ROLERUN_TOKEN"] {
        for url in [WORKSPACE, DEFAULT, GATEWAY] {
            assert_eq!(tools(port, url, t).await, ["in_set"], "{t} {url}");
        }
    }
    assert!(tools(port, WORKSPACE, "ROLESEL_TOKEN").await.is_empty());
    assert!(tools(port, WORKSPACE, "ROLEREAD_TOKEN").await.is_empty());
    // The role's instructions reach a connection to this workspace, appended to the server's own.
    set_access(
        &db,
        json!({"access": "runnables", "scripts": ["u/test-user/in_set"], "instructions": "ROLE_TEXT"}),
    )
    .await;
    let init = json!({"protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": {"name": "t", "version": "1"}});
    let text = mcp(port, WORKSPACE, "ROLEPLAIN_TOKEN", "initialize", init).await["result"]
        ["instructions"]
        .as_str()
        .unwrap_or_default()
        .to_string();
    assert!(
        text.ends_with("\n\nROLE_TEXT") && text.len() > "ROLE_TEXT".len() + 2,
        "{text}"
    );
    // The consent page's preview of a sign-in bound here lists what the connection lists.
    let preview: Value = reqwest::Client::new()
        .get(format!(
            "http://localhost:{port}/api/w/test-workspace/mcp/runnable_tools"
        ))
        .bearer_auth("SECRET_TOKEN")
        .send()
        .await?
        .json()
        .await?;
    let names: Vec<&str> = preview
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|t| t["name"].as_str())
        .collect();
    assert_eq!(names, ["in_set"], "{preview}");
    // A credential holding back its owner's admin rights is previewed without them: a script only
    // an admin reads is listed to the full credential alone.
    sqlx::raw_sql(
        "INSERT INTO script (workspace_id, created_by, content, schema, summary, description, path, hash, language, lock) VALUES
            ('test-workspace', 'test-user-2', 'export function main() { return 1 }', '{}', '', '', 'u/test-user-2/private', 7788403, 'bun', '');
         INSERT INTO token (token_hash, token_prefix, email, label, super_admin, admin)
         VALUES (encode(sha256('NOADMIN_TOKEN'::bytea), 'hex'), 'NOADMIN_TO', 'test@windmill.dev', 'mcp', false, false);",
    )
    .execute(&db)
    .await?;
    set_access(
        &db,
        json!({"access": "runnables", "scripts": ["u/test-user/in_set", "u/test-user-2/private"]}),
    )
    .await;
    let preview = |bearer: &'static str| async move {
        let tools: Value = reqwest::Client::new()
            .get(format!(
                "http://localhost:{port}/api/w/test-workspace/mcp/runnable_tools"
            ))
            .bearer_auth(bearer)
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        let mut names: Vec<String> = tools
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|t| t["name"].as_str().map(str::to_string))
            .collect();
        names.sort();
        names
    };
    assert_eq!(preview("SECRET_TOKEN").await, ["in_set", "private"]);
    assert_eq!(preview("NOADMIN_TOKEN").await, ["in_set"]);
    set_access(
        &db,
        json!({"access": "runnables", "scripts": ["u/test-user/in_set"]}),
    )
    .await;
    let call = |url: &'static str, token: &'static str, name: &'static str, args: Value| async move {
        mcp(
            port,
            url,
            token,
            "tools/call",
            json!({"name": name, "arguments": args}),
        )
        .await
    };
    for (name, refused) in [
        ("outside", "outside this token's selection"),
        ("listJobs", ""),
    ] {
        let out = call(WORKSPACE, "ROLESESS_TOKEN", name, json!({})).await;
        let msg = out["error"]["message"].as_str().unwrap_or_default();
        assert!(!msg.is_empty() && msg.contains(refused), "{name}: {out}");
    }
    let ws = json!({"workspace_id": "test-workspace"});
    for (url, name) in [(DEFAULT, "list_workspace_items"), (GATEWAY, "listJobs")] {
        let out = call(url, "ROLEUNBOUND_TOKEN", name, ws.clone()).await;
        let msg = out["error"]["message"].as_str().unwrap_or_default();
        assert!(
            msg.contains("/api/mcp/w/test-workspace/mcp"),
            "{name}: {out}"
        );
    }

    // A workspace that disables direct deployment lists the read-and-run tools, as the consent
    // page shows it.
    sqlx::raw_sql(
        "UPDATE workspace_settings SET role_overrides = NULL WHERE workspace_id = 'test-workspace';
         INSERT INTO workspace_protection_rule (workspace_id, name, rules, bypass_groups, bypass_users)
         VALUES ('test-workspace', 'locked', 1, '{}', '{}');",
    )
    .execute(&db)
    .await?;
    windmill_common::roles::invalidate_workspace_roles_cache("test-workspace");
    windmill_common::workspaces::invalidate_protection_rules_cache("test-workspace");
    for t in ["ROLESESS_TOKEN", "ROLEUNBOUND_TOKEN"] {
        let listed = tools(port, DEFAULT, t).await;
        assert!(
            has(&listed, "run_script")
                && !has(&listed, "deploy_workspace_item")
                && has(&listed, "get_workspace_context"),
            "{t}: {listed:?}"
        );
    }
    sqlx::query("DELETE FROM workspace_protection_rule WHERE workspace_id = 'test-workspace'")
        .execute(&db)
        .await?;
    windmill_common::workspaces::invalidate_protection_rules_cache("test-workspace");

    set_access(&db, json!({"access": "read_only"})).await;
    // A connection covering several workspaces lists what the best of them gives.
    let listed = tools(port, DEFAULT, "ROLEUNBOUND_TOKEN").await;
    assert!(
        has(&listed, "list_workspace_items") && !has(&listed, "run_script"),
        "{listed:?}"
    );
    for url in [WORKSPACE, DEFAULT, GATEWAY] {
        let t = tools(port, url, "ROLEPLAIN_TOKEN").await;
        assert!(has(&t, "list_workspace_items"), "{url}: {t:?}");
        assert!(
            !has(&t, "listJobs") && !has(&t, "run_script"),
            "{url}: {t:?}"
        );
    }
    assert!(tools(port, WORKSPACE, "ROLESEL_TOKEN").await.is_empty());
    let out = call(
        DEFAULT,
        "ROLEUNBOUND_TOKEN",
        "run_script",
        json!({"workspace_id": "test-workspace", "path": "u/test-user/in_set", "args": {}}),
    )
    .await;
    assert!(
        out["error"]["message"]
            .as_str()
            .is_some_and(|m| m.contains("in workspace test-workspace this session can only read")),
        "{out}"
    );
    let out = call(DEFAULT, "ROLEUNBOUND_TOKEN", "list_workspaces", json!({})).await;
    assert!(out["result"].to_string().contains("read only"), "{out}");

    let listed = |bearer: &'static str| async move {
        reqwest::Client::new()
            .get(format!(
                "http://localhost:{port}/api/mcp/gateway/oauth/server/workspace_access"
            ))
            .bearer_auth(bearer)
            .send()
            .await
            .unwrap()
    };
    let access: Value = listed("SECRET_TOKEN").await.json().await?;
    let here = access
        .as_array()
        .unwrap()
        .iter()
        .find(|w| w["id"] == "test-workspace")
        .unwrap();
    assert_eq!(here["access"], json!("read_only"));
    assert!(
        !listed("ROLEUNBOUND_TOKEN").await.status().is_success(),
        "a scoped token must not list its owner's other workspaces"
    );

    set_access(&db, json!({"access": "off"})).await;
    assert!(tools(port, WORKSPACE, "ROLESEL_TOKEN").await.is_empty());
    assert_eq!(
        tools(port, DEFAULT, "ROLESESS_TOKEN").await,
        ["list_workspaces"]
    );
    let out = call(DEFAULT, "ROLESESS_TOKEN", "list_workspace_items", ws).await;
    assert!(
        out["error"]["message"]
            .as_str()
            .is_some_and(|m| m.contains("no MCP access")),
        "{out}"
    );

    // A role nothing defines any more fails closed where a setting exists.
    set_access(&db, json!({"access": "read_run"})).await;
    sqlx::query("UPDATE usr SET workspace_role = 'gone' WHERE workspace_id = 'test-workspace' AND username = 'test-user'")
        .execute(&db)
        .await?;
    windmill_common::roles::invalidate_member_role_cache("test-workspace", "test-user");
    assert_eq!(
        tools(port, DEFAULT, "ROLESESS_TOKEN").await,
        ["list_workspaces"]
    );
    Ok(())
}

#[sqlx::test(fixtures("base"))]
async fn mcp_tokens_reach_mcp_alone(db: Pool<Postgres>) -> anyhow::Result<()> {
    initialize_tracing().await;
    token(
        &db,
        "MCPONLY_TOKEN",
        "test@windmill.dev",
        &["mcp:all", "mcp:session"],
        true,
    )
    .await;
    let server = ApiServer::start_mcp(db.clone()).await?;
    let port = server.addr.port();
    let list = mcp(port, DEFAULT, "MCPONLY_TOKEN", "tools/list", json!({})).await;
    assert!(list["result"]["tools"].is_array(), "{list}");

    let client = reqwest::Client::new();
    for route in [
        "w/test-workspace/scripts/list",
        "w/test-workspace/jobs/list",
        "w/test-workspace/variables/list",
    ] {
        let status = client
            .get(format!("http://localhost:{port}/api/{route}"))
            .bearer_auth("MCPONLY_TOKEN")
            .send()
            .await?
            .status();
        assert_eq!(status, 403, "{route}");
    }

    for (scopes, ok) in [
        (vec!["mcp:all", "scripts:read"], false),
        (vec!["mcp:all", "if_jobs:filter_tags:deno"], true),
    ] {
        let status = client
            .post(format!("http://localhost:{port}/api/users/tokens/create"))
            .bearer_auth("SECRET_TOKEN")
            .json(&json!({"label": "mixed", "scopes": scopes}))
            .send()
            .await?
            .status();
        assert_eq!(status.is_success(), ok, "{scopes:?}: {status}");
    }
    Ok(())
}

/// What the consent page shows for a workspace and what a connection there is served are worked
/// out apart (batched, and per call); with and without the owner's admin rights they must agree.
#[cfg(feature = "enterprise")]
#[sqlx::test(fixtures("base"))]
async fn consent_access_matches_what_a_connection_gets(db: Pool<Postgres>) -> anyhow::Result<()> {
    initialize_tracing().await;
    // An admin holding the operator role. Without admin rights it is still no operator, so only
    // the role's MCP setting binds it.
    // Its own workspace: the roles caches are keyed by workspace and shared across tests.
    sqlx::raw_sql(
        "INSERT INTO workspace (id, name, owner) VALUES ('mcp-cmp', 'mcp-cmp', 'test-user');
         INSERT INTO workspace_settings (workspace_id) VALUES ('mcp-cmp');
         INSERT INTO group_ (workspace_id, name, summary, extra_perms) VALUES ('mcp-cmp', 'all', 'All users', '{}');
         INSERT INTO usr (workspace_id, email, username, is_admin, role, operator)
         VALUES ('mcp-cmp', 'test@windmill.dev', 'test-user', true, 'Admin', true);",
    )
    .execute(&db)
    .await?;
    let server = ApiServer::start_mcp(db.clone()).await?;
    let port = server.addr.port();
    let level = |tools: &[String]| match () {
        _ if tools.iter().any(|t| t == "deploy_workspace_item") => "full",
        _ if tools.iter().any(|t| t == "run_script") => "read_run",
        _ => "read",
    };
    let shown = |access: &str| match access {
        "build_and_run" | "run_and_edit" => "full",
        "read_and_run" => "read_run",
        _ => "read",
    };
    // With admin rights, then without.
    let cases = [
        (
            json!({"operator": {"capabilities": {"run": false}}}),
            ["full", "full"],
        ),
        (
            json!({"operator": {"capabilities": {}, "mcp": {"access": "read_run"}}}),
            ["read_run", "read_run"],
        ),
    ];
    for (i, (o, expected)) in cases.iter().enumerate() {
        sqlx::query(
            "UPDATE workspace_settings SET role_overrides = $1 WHERE workspace_id = 'mcp-cmp'",
        )
        .bind(o)
        .execute(&db)
        .await?;
        windmill_common::roles::invalidate_workspace_roles_cache("mcp-cmp");
        for (admin, expected) in [true, false].into_iter().zip(expected) {
            let name = format!("CMP_{i}_{admin}_TOKEN");
            sqlx::query(
                "INSERT INTO token (token_hash, token_prefix, email, label, super_admin, scopes, workspace_id, admin)
                 VALUES (encode(sha256($1::text::bytea), 'hex'), left($1::text, 10), 'test@windmill.dev', 'mcp', false,
                         ARRAY['mcp:all', 'mcp:session'], 'mcp-cmp', $2)",
            )
            .bind(&name)
            .bind(admin)
            .execute(&db)
            .await?;
            let served = level(&tools(port, "/api/mcp/w/mcp-cmp/mcp", &name).await);
            assert_eq!(served, *expected, "{o} admin={admin}");
            let page: Value = reqwest::Client::new()
                .get(format!(
                    "http://localhost:{port}/api/mcp/gateway/oauth/server/workspace_access?admin={admin}"
                ))
                .bearer_auth("SECRET_TOKEN")
                .send()
                .await?
                .json()
                .await?;
            let here = page
                .as_array()
                .unwrap()
                .iter()
                .find(|w| w["id"] == "mcp-cmp")
                .unwrap();
            assert_eq!(
                shown(here["access"].as_str().unwrap()),
                served,
                "{o} admin={admin}: page {here}"
            );
        }
    }
    Ok(())
}
