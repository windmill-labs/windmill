//! Client mistakes on the app write endpoints answer 4xx, and a labels-only update is an update.
//!
//! Users from the `base` fixture: test-user (admin, token SECRET_TOKEN).

use reqwest::multipart;
use serde_json::{json, Value};
use sqlx::{Pool, Postgres};
use windmill_test_utils::*;

const ADMIN: &str = "SECRET_TOKEN";

fn raw_form(app: &Value) -> anyhow::Result<multipart::Form> {
    Ok(multipart::Form::new()
        .part(
            "app",
            multipart::Part::text(app.to_string()).mime_str("application/json")?,
        )
        .part("js", multipart::Part::text("console.log('app')")))
}

async fn post_raw(url: String, app: &Value) -> anyhow::Result<(u16, String)> {
    let resp = reqwest::Client::new()
        .post(url)
        .bearer_auth(ADMIN)
        .multipart(raw_form(app)?)
        .send()
        .await?;
    Ok((resp.status().as_u16(), resp.text().await?))
}

#[sqlx::test(fixtures("base"))]
async fn test_app_write_client_errors(db: Pool<Postgres>) -> anyhow::Result<()> {
    initialize_tracing().await;
    let server = ApiServer::start(db.clone()).await?;
    let ws = format!(
        "http://localhost:{}/api/w/test-workspace",
        server.addr.port()
    );

    // A multipart `app` field that does not deserialize is the caller's mistake.
    let (status, body) = post_raw(
        format!("{ws}/apps/create_raw"),
        &json!({ "path": "u/test-user/bad", "summary": "", "value": {}, "policy": { "execution_mode": "nope" } }),
    )
    .await?;
    assert_eq!(status, 400, "{body}");

    // A raw update stores its bundle under the version it creates, so it needs a value.
    let path = "u/test-user/raw";
    let app = json!({
        "path": path,
        "summary": "",
        "value": { "files": {}, "runnables": {} },
        "policy": { "execution_mode": "publisher", "triggerables_v2": {} },
    });
    let (status, body) = post_raw(format!("{ws}/apps/create_raw"), &app).await?;
    assert_eq!(status, 201, "{body}");
    let (status, body) = post_raw(
        format!("{ws}/apps/update_raw/{path}"),
        &json!({ "summary": "renamed" }),
    )
    .await?;
    assert_eq!(status, 400, "{body}");

    // Labels alone are a complete update.
    let resp = reqwest::Client::new()
        .post(format!("{ws}/apps/update/{path}"))
        .bearer_auth(ADMIN)
        .json(&json!({ "labels": ["a", "b"] }))
        .send()
        .await?;
    assert_eq!(resp.status(), 200, "{}", resp.text().await?);
    let labels: Option<Vec<String>> = sqlx::query_scalar(
        "SELECT labels FROM app WHERE path = $1 AND workspace_id = 'test-workspace'",
    )
    .bind(path)
    .fetch_one(&db)
    .await?;
    assert_eq!(labels, Some(vec!["a".to_string(), "b".to_string()]));

    Ok(())
}
