use axum::{extract::State, http::StatusCode, response::IntoResponse, routing::post, Json, Router};
use serde_json::{json, Value};
use sqlx::{Pool, Postgres};
use std::sync::{
    atomic::{AtomicUsize, Ordering},
    Arc,
};
use std::time::Duration;
use windmill_common::{flows::FlowValue, jobs::JobPayload};
use windmill_test_utils::{
    completed_job, in_test_worker, listen_for_completed_jobs, ApiServer, RunJob, StreamFind,
};

const MEMORY_ID: &str = "0199c0de-0000-7000-8000-000000000002";

fn sse(events: &[Value]) -> String {
    events
        .iter()
        .map(|e| format!("event: {}\ndata: {e}\n\n", e["type"].as_str().unwrap()))
        .collect()
}

/// Claude as far as replayed thinking goes: a block is signed with the system prompt it was
/// produced under, and refused under another one.
async fn claude(
    State(refused): State<Arc<AtomicUsize>>,
    Json(body): Json<Value>,
) -> axum::response::Response {
    let system = body["system"][0]["text"].as_str().unwrap();
    let messages = body["messages"].as_array().unwrap();
    let stale = messages
        .iter()
        .filter_map(|m| m["content"].as_array())
        .flatten()
        .any(|b| b["type"] == "thinking" && b["signature"] != system);
    if stale {
        refused.fetch_add(1, Ordering::SeqCst);
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({"type":"error","error":{"type":"invalid_request_error","message":
                "messages.1.content.0: Invalid `signature` in `thinking` block. The block is bound to a different conversation. Remove the block."}})),
        )
            .into_response();
    }
    let answering_tool = messages.last().unwrap()["content"][0]["type"] == "tool_result";
    let mut events = vec![json!({"type":"message_start","message":{"usage":{"input_tokens":1}}})];
    if answering_tool {
        events.extend([
            json!({"type":"content_block_start","index":0,"content_block":{"type":"text","text":""}}),
            json!({"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":"done"}}),
            json!({"type":"content_block_stop","index":0}),
            json!({"type":"message_delta","delta":{"stop_reason":"end_turn"},"usage":{"output_tokens":1}}),
        ]);
    } else {
        events.extend([
            json!({"type":"content_block_start","index":0,"content_block":{"type":"thinking","thinking":""}}),
            json!({"type":"content_block_delta","index":0,"delta":{"type":"thinking_delta","thinking":"hm"}}),
            json!({"type":"content_block_delta","index":0,"delta":{"type":"signature_delta","signature":system}}),
            json!({"type":"content_block_stop","index":0}),
            json!({"type":"content_block_start","index":1,"content_block":{"type":"tool_use","id":format!("t{}", messages.len()),"name":"echo","input":{}}}),
            json!({"type":"content_block_delta","index":1,"delta":{"type":"input_json_delta","partial_json":"{\"x\":\"a\"}"}}),
            json!({"type":"content_block_stop","index":1}),
            json!({"type":"message_delta","delta":{"stop_reason":"tool_use"},"usage":{"output_tokens":1}}),
        ]);
    }
    events.push(json!({"type":"message_stop"}));
    ([("content-type", "text/event-stream")], sse(&events)).into_response()
}

async fn run_agent(db: &Pool<Postgres>, base: &str, system: &str) -> anyhow::Result<()> {
    let server = ApiServer::start(db.clone()).await?;
    let flow: FlowValue = serde_json::from_value(json!({ "modules": [{"id":"agent","value":{
        "type":"aiagent",
        "tools":[{"id":"t0","summary":"echo","value":{
            "type":"rawscript", "language":"bun", "input_transforms":{},
            "content":"export async function main(x: string) { return x }"
        }}],
        "input_transforms":{
            "provider":{"type":"static","value":{"kind":"anthropic","model":"claude-opus-5-6","reasoning_effort":"high","resource":{"api_key":"k","base_url":base}}},
            "system_prompt":{"type":"static","value":system},
            "user_message":{"type":"static","value":"echo"},
            "memory":{"type":"static","value":{"kind":"auto","context_length":10,"memory_id":MEMORY_ID}}
        }
    }}]}))?;
    let payload = JobPayload::RawFlow {
        value: flow,
        path: Some("u/test/thinking".into()),
        restarted_from: None,
    };
    let id = RunJob::from(payload).push(db).await;
    let notifications = listen_for_completed_jobs(db).await;
    tokio::time::timeout(
        Duration::from_secs(45),
        in_test_worker(db, notifications.find(&id), server.addr.port()),
    )
    .await?;
    let job = completed_job(id, db).await;
    server.close().await?;
    assert!(job.success, "{:?}", job.result);
    Ok(())
}

async fn memory(db: &Pool<Postgres>) -> anyhow::Result<String> {
    Ok(sqlx::query_scalar(
        "SELECT messages::text FROM ai_agent_memory WHERE conversation_id = $1::uuid",
    )
    .bind(MEMORY_ID)
    .fetch_one(db)
    .await?)
}

/// Memory carries thinking from one run to the next, and the system prompt is a step input that
/// can differ on each.
#[sqlx::test(fixtures("base"))]
#[serial_test::serial]
async fn agent_with_memory_survives_a_changed_system_prompt(
    db: Pool<Postgres>,
) -> anyhow::Result<()> {
    std::env::set_var("ALLOW_PRIVATE_AI_BASE_URLS", "true");
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
    let base = format!("http://{}/v1", listener.local_addr()?);
    let refused = Arc::new(AtomicUsize::new(0));
    let router = Router::new()
        .route("/v1/messages", post(claude))
        .with_state(refused.clone());
    let stub = tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });

    run_agent(&db, &base, "prompt one").await?;
    assert!(memory(&db).await?.contains("prompt one"));

    run_agent(&db, &base, "prompt two").await?;
    assert_eq!(refused.load(Ordering::SeqCst), 1);
    // The refused thinking is gone from memory, so later runs are not refused over it again.
    let stored = memory(&db).await?;
    assert!(!stored.contains("prompt one"), "{stored}");
    assert!(stored.contains("prompt two"), "{stored}");
    stub.abort();
    Ok(())
}
