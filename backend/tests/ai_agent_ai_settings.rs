//! An AI agent step whose provider names `$ai_settings` calls the model through the API's AI
//! proxy, on the workspace AI settings' key and policy.

use axum::{extract::State, http::HeaderMap, response::IntoResponse, routing::post, Json, Router};
use serde_json::{json, Value};
use sqlx::{Pool, Postgres};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use windmill_common::{flows::FlowValue, jobs::JobPayload};
use windmill_test_utils::{
    completed_job, in_test_worker, listen_for_completed_jobs, ApiServer, CompletedJob, RunJob,
    StreamFind,
};

type Calls = Arc<Mutex<Vec<(HeaderMap, Value)>>>;

/// Answers `m1` with a one-word stream, and throttles every other model.
async fn model(
    State(calls): State<Calls>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> axum::response::Response {
    let throttled = body["model"] != "m1";
    calls.lock().unwrap().push((headers, body));
    if throttled {
        return (
            axum::http::StatusCode::TOO_MANY_REQUESTS,
            [("retry-after-ms", "1")],
            "slow down",
        )
            .into_response();
    }
    let delta = json!({"choices":[{"index":0,"delta":{"role":"assistant","content":"hi"},"finish_reason":null}]});
    let end = json!({"choices":[{"index":0,"delta":{},"finish_reason":"stop"}]});
    (
        [("content-type", "text/event-stream")],
        format!("data: {delta}\n\ndata: {end}\n\ndata: [DONE]\n\n"),
    )
        .into_response()
}

async fn run_agent(db: &Pool<Postgres>, port: u16, kind: &str, model: &str) -> CompletedJob {
    let flow: FlowValue = serde_json::from_value(json!({"modules": [{"id": "agent", "value": {
        "type": "aiagent",
        "tools": [],
        "input_transforms": {
            "provider": {"type": "static", "value": {"kind": kind, "model": model, "resource": "$ai_settings"}},
            "user_message": {"type": "static", "value": "hello"}
        }
    }}]}))
    .unwrap();
    let id = RunJob::from(JobPayload::RawFlow { value: flow, path: None, restarted_from: None })
        .push(db)
        .await;
    let notifications = listen_for_completed_jobs(db).await;
    tokio::time::timeout(
        Duration::from_secs(60),
        in_test_worker(db, notifications.find(&id), port),
    )
    .await
    .expect("flow timed out");
    completed_job(id, db).await
}

/// Through the settings route: the proxy caches the switch with the credentials, and only that
/// save clears the entry.
async fn save_ai_settings(port: u16, config: Value) -> anyhow::Result<()> {
    let resp = reqwest::Client::new()
        .post(format!(
            "http://localhost:{port}/api/w/test-workspace/workspaces/edit_copilot_config"
        ))
        .header("Authorization", "Bearer SECRET_TOKEN")
        .json(&config)
        .send()
        .await?;
    assert!(resp.status().is_success(), "{}", resp.text().await?);
    Ok(())
}

#[sqlx::test(fixtures("base"))]
#[serial_test::serial]
async fn agent_step_on_ai_settings_goes_through_the_proxy(
    db: Pool<Postgres>,
) -> anyhow::Result<()> {
    // The stub listens on loopback, which the proxy's SSRF check refuses without this.
    std::env::set_var("ALLOW_PRIVATE_AI_BASE_URLS", "true");
    let calls = Calls::default();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
    let base = format!("http://{}/v1", listener.local_addr()?);
    let stub = tokio::spawn({
        let router = Router::new()
            .route("/v1/chat/completions", post(model))
            .with_state(calls.clone());
        async move { axum::serve(listener, router).await }
    });
    let server = ApiServer::start(db.clone()).await?;
    let port = server.addr.port();

    // With no AI settings at all, the call fails rather than falling back to the free tier.
    let job = run_agent(&db, port, "anthropic", "claude-x").await;
    assert!(!job.success);
    let error = job.json_result().unwrap().to_string();
    assert!(
        error.contains("Anthropic is not configured in the AI settings"),
        "{error}"
    );

    sqlx::query(
        "INSERT INTO resource (workspace_id, path, value, resource_type)
         VALUES ('test-workspace', 'u/test-user/stub', $1, 'customai')",
    )
    .bind(json!({"base_url": base, "api_key": "provider-key"}))
    .execute(&db)
    .await?;
    sqlx::query(
        "UPDATE workspace_settings SET ai_config = $1 WHERE workspace_id = 'test-workspace'",
    )
    .bind(json!({
        "providers": {"customai": {"resource_path": "u/test-user/stub", "models": ["m1", "busy"]}},
        "max_tokens_per_model": {"customai:m1": 7}
    }))
    .execute(&db)
    .await?;
    let job = run_agent(&db, port, "customai", "m1").await;
    assert!(job.success, "{:?}", job.json_result());
    assert_eq!(job.json_result().unwrap()["output"], "hi");
    {
        let calls = calls.lock().unwrap();
        let (headers, body) = &calls[0];
        assert_eq!(headers["authorization"], "Bearer provider-key");
        assert!(
            headers.get("x-provider").is_none() && headers.get("x-windmill-ai-settings").is_none()
        );
        assert_eq!(body["max_completion_tokens"], 7, "{body}");
    }

    // The proxy sends a throttled call once and passes the 429 on, so the worker retries it
    // and the provider sees the worker's attempts only.
    calls.lock().unwrap().clear();
    let job = run_agent(&db, port, "customai", "busy").await;
    assert!(!job.success);
    let error = job.json_result().unwrap().to_string();
    assert!(error.contains("429"), "{error}");
    assert_eq!(
        calls.lock().unwrap().len(),
        1 + windmill_ai::retry::MAX_RETRIES as usize
    );

    calls.lock().unwrap().clear();
    save_ai_settings(
        port,
        json!({
            "providers": {"customai": {"resource_path": "u/test-user/stub", "models": ["m1", "busy"]}},
            "workspace_models_in_flows_disabled": true
        }),
    )
    .await?;
    let job = run_agent(&db, port, "customai", "m1").await;
    let error = job.json_result().unwrap().to_string();
    assert!(
        !job.success && error.contains("turned off for flows"),
        "{error}"
    );
    assert!(calls.lock().unwrap().is_empty());

    // On the instance's providers, the workspace's own switch still holds.
    sqlx::query(
        "INSERT INTO resource (workspace_id, path, value, resource_type)
         VALUES ('admins', 'u/admin/stub', $1, 'customai')",
    )
    .bind(json!({"base_url": base, "api_key": "provider-key"}))
    .execute(&db)
    .await?;
    sqlx::query("INSERT INTO global_settings (name, value) VALUES ('ai_config', $1)")
        .bind(
            json!({"providers": {"customai": {"resource_path": "u/admin/stub", "models": ["m1"]}}}),
        )
        .execute(&db)
        .await?;
    save_ai_settings(port, json!({})).await?;
    let job = run_agent(&db, port, "customai", "m1").await;
    assert!(job.success, "{:?}", job.json_result());
    save_ai_settings(port, json!({"workspace_models_in_flows_disabled": true})).await?;
    let job = run_agent(&db, port, "customai", "m1").await;
    let error = job.json_result().unwrap().to_string();
    assert!(
        !job.success && error.contains("turned off for flows"),
        "{error}"
    );

    stub.abort();
    server.close().await?;
    Ok(())
}
