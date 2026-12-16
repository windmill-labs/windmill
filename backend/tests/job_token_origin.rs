//! A run started through the API records the token it was started with, which the run page
//! reads back with its label.

use serde_json::json;
use sqlx::{Pool, Postgres};
use windmill_test_utils::*;

#[sqlx::test(fixtures("base", "hello"))]
async fn get_job_names_the_token_that_started_it(db: Pool<Postgres>) -> anyhow::Result<()> {
    initialize_tracing().await;
    let server = ApiServer::start(db.clone()).await?;
    let port = server.addr.port();
    sqlx::query(
        "INSERT INTO token (token_hash, token_prefix, token, email, label, super_admin, workspace_id)
         VALUES (encode(sha256('CIBOT_TOKEN_SECRET'::bytea), 'hex'), 'CIBOT_TOKE', 'CIBOT_TOKEN_SECRET',
                 'test@windmill.dev', 'ci bot', false, 'test-workspace')",
    )
    .execute(&db)
    .await?;
    let client = reqwest::Client::new();
    let base = format!("http://localhost:{port}/api/w/test-workspace");

    let resp = client
        .post(format!("{base}/jobs/run/p/f/system/hello"))
        .bearer_auth("CIBOT_TOKEN_SECRET")
        .json(&json!({}))
        .send()
        .await?;
    assert!(resp.status().is_success(), "{}", resp.text().await?);
    let id = resp.text().await?;

    let job: serde_json::Value = client
        .get(format!("{base}/jobs_u/get/{id}"))
        .bearer_auth("SECRET_TOKEN")
        .send()
        .await?
        .json()
        .await?;
    assert_eq!(job["token_prefix"], "CIBOT_TOKE");
    assert_eq!(job["token_label"], "ci bot");
    Ok(())
}
