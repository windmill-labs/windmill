//! A flow preview with `use_drafts` runs the caller's own drafts of the workspace scripts its
//! steps name and of the AI agents they link, and never another user's.

use serde_json::{json, Value};
use sqlx::{Pool, Postgres};
use windmill_test_utils::*;

async fn save_draft(db: &Pool<Postgres>, email: &str, path: &str, content: &str) {
    sqlx::query(
        "INSERT INTO draft (workspace_id, path, typ, email, value)
         VALUES ('test-workspace', $1, 'script', $2, $3)",
    )
    .bind(path)
    .bind(email)
    .bind(json!({ "content": content, "language": "bun" }))
    .execute(db)
    .await
    .unwrap();
}

#[sqlx::test(fixtures("base"))]
async fn test_flow_preview_uses_own_drafts(db: Pool<Postgres>) -> anyhow::Result<()> {
    initialize_tracing().await;
    let server = ApiServer::start(db.clone()).await?;
    let port = server.addr.port();

    let step = "u/test-user-2/step";
    save_draft(
        &db,
        "test2@windmill.dev",
        step,
        "export function main() { return 'mine' }",
    )
    .await;
    save_draft(
        &db,
        "test@windmill.dev",
        step,
        "export function main() { return 'theirs' }",
    )
    .await;

    // Agent drafts linking each other, the first one's tool also naming the drafted script: the
    // script swap must reach that tool, and the links must not expand without end.
    let agent = "u/test-user-2/agent";
    let other = "u/test-user-2/other";
    // Linked only among the tools `agent`'s draft replaces, so its draft never runs.
    let replaced = "u/test-user-2/replaced";
    let agent_tool = |id: &str, path: &str| {
        json!({ "id": id, "value": { "tool_type": "flowmodule", "type": "aiagent",
            "agent": path, "input_transforms": {}, "tools": [] } })
    };
    for (path, tools) in [
        (
            agent,
            json!([{ "id": "t", "value": { "tool_type": "flowmodule", "type": "script",
            "path": step, "input_transforms": {} } }, agent_tool("o", other)]),
        ),
        (other, json!([agent_tool("a", agent)])),
        (replaced, json!([])),
    ] {
        sqlx::query(
            "INSERT INTO draft (workspace_id, path, typ, email, value)
             VALUES ('test-workspace', $1, 'resource', 'test2@windmill.dev', $2)",
        )
        .bind(path)
        .bind(json!({ "resource_type": "ai_agent",
            "args": { "system_prompt": "draft prompt", "tools": tools } }))
        .execute(&db)
        .await?;
    }

    // A link to a resource that is not an agent: its draft, credentials and all, must not inline.
    let db_resource = "u/test-user-2/db";
    sqlx::query(
        "INSERT INTO draft (workspace_id, path, typ, email, value)
         VALUES ('test-workspace', $1, 'resource', 'test2@windmill.dev', $2)",
    )
    .bind(db_resource)
    .bind(json!({ "resource_type": "postgresql", "args": { "password": "secret" } }))
    .execute(&db)
    .await?;

    let script_step = json!({ "type": "script", "path": step, "input_transforms": {} });
    let flow = json!({ "modules": [
        { "id": "a", "value": script_step },
        { "id": "l", "value": { "type": "forloopflow", "iterator": { "type": "javascript", "expr": "[1]" },
            "skip_failures": false, "modules": [{ "id": "b", "value": script_step }] } },
        // Its preprocessor runs only as a script step, so the deployed script stays.
        { "id": "p", "value": script_step, "apply_preprocessor": true },
        { "id": "g", "value": { "type": "aiagent", "agent": agent, "input_transforms": {},
            "tools": [agent_tool("r", replaced)] } },
        { "id": "h", "value": { "type": "aiagent", "agent": other, "input_transforms": {}, "tools": [] } },
        { "id": "k", "value": { "type": "aiagent", "agent": db_resource, "input_transforms": {}, "tools": [] } },
    ]});
    let preview = |use_drafts: bool, agent_overrides: Value| {
        let (flow, db) = (&flow, &db);
        async move {
            let id = reqwest::Client::new()
                .post(format!(
                    "http://localhost:{port}/api/w/test-workspace/jobs/run/preview_flow"
                ))
                .bearer_auth("SECRET_TOKEN_2")
                .json(
                    &json!({ "args": {}, "value": flow, "use_drafts": use_drafts,
                    "agent_overrides": agent_overrides }),
                )
                .send()
                .await
                .unwrap()
                .error_for_status()
                .unwrap()
                .text()
                .await
                .unwrap();
            sqlx::query_scalar::<_, Value>("SELECT raw_flow FROM v2_job WHERE id = $1::uuid")
                .bind(id)
                .fetch_one(db)
                .await
                .unwrap()
        }
    };

    let raw_flow = preview(true, Value::Null).await;
    for s in [
        &raw_flow["modules"][0]["value"],
        &raw_flow["modules"][1]["value"]["modules"][0]["value"],
    ] {
        assert_eq!(
            (&s["type"], &s["path"]),
            (&json!("rawscript"), &json!(step)),
            "{s}"
        );
        assert!(s["content"].as_str().unwrap().contains("mine"), "{s}");
    }
    assert_eq!(raw_flow["modules"][2]["value"]["type"], "script");
    let g = &raw_flow["modules"][3]["value"];
    assert!(g.get("agent").is_none(), "{g}");
    assert_eq!(
        g["input_transforms"]["system_prompt"]["value"], "draft prompt",
        "{g}"
    );
    assert_eq!(g["tools"][0]["value"]["type"], "rawscript", "{g}");
    assert_eq!(g["tools"][1]["value"]["agent"], other, "{g}");
    assert_eq!(raw_flow["modules"][5]["value"]["agent"], db_resource);

    let linked: Value = reqwest::Client::new()
        .post(format!(
            "http://localhost:{port}/api/w/test-workspace/drafts/linked"
        ))
        .bearer_auth("SECRET_TOKEN_2")
        .json(&json!({ "flow": { "value": flow } }))
        .send()
        .await?
        .json()
        .await?;
    assert_eq!(
        linked,
        json!([{ "kind": "agent", "path": agent }, { "kind": "agent", "path": other },
               { "kind": "script", "path": step }])
    );

    // The AI chat's and MCP's flow test asks for the drafts too.
    set_jwt_secret().await;
    let started: Value = reqwest::Client::new()
        .post(format!(
            "http://localhost:{port}/api/w/test-workspace/ai_session_tools/test_run_flow"
        ))
        .bearer_auth("SECRET_TOKEN_2")
        .json(
            &json!({ "args": { "path": "u/test-user-2/flow" }, "context": { "run": { "phase": "start", "args": {},
            "target": { "kind": "flow_preview", "path": "u/test-user-2/flow", "value": flow,
                "memory_id": null, "fresh_conversation": true } } } }),
        )
        .send()
        .await?
        .json()
        .await?;
    assert_eq!(started["is_error"], false, "{started}");
    let content: Option<String> = sqlx::query_scalar(
        "SELECT raw_flow->'modules'->0->'value'->>'content' FROM v2_job WHERE id::text = $1",
    )
    .bind(started["text"].as_str())
    .fetch_one(&db)
    .await?;
    assert!(content.is_some_and(|c| c.contains("mine")), "{started}");

    let raw_flow = preview(false, Value::Null).await;
    assert_eq!(raw_flow["modules"][0]["value"]["type"], "script");
    assert_eq!(raw_flow["modules"][3]["value"]["agent"], agent);

    // An agent the caller sends (the CLI's local file) replaces the link before drafts apply.
    let raw_flow = preview(true, json!({ other: { "system_prompt": "sent" } })).await;
    let h = &raw_flow["modules"][4]["value"];
    assert!(h.get("agent").is_none(), "{h}");
    assert_eq!(
        h["input_transforms"]["system_prompt"]["value"], "sent",
        "{h}"
    );
    Ok(())
}
