//! `job_helpers/v2/polars_connection_settings` for an S3 resource path returns the resource's
//! bucket as `s3_bucket`: clients address objects as `s3://{s3_bucket}/<key>`, so a missing
//! bucket turns into `s3://None/...` in the Python client.
#![cfg(all(feature = "private", feature = "parquet"))]

use serde_json::json;
use sqlx::{Pool, Postgres};
use windmill_test_utils::*;

#[sqlx::test(fixtures("base"))]
async fn polars_settings_for_an_s3_resource_path_return_its_bucket(
    db: Pool<Postgres>,
) -> anyhow::Result<()> {
    initialize_tracing().await;
    let server = ApiServer::start(db.clone()).await?;
    let port = server.addr.port();

    sqlx::query(
        "INSERT INTO resource (workspace_id, path, value, resource_type)
        VALUES ('test-workspace', 'u/test-user/my_s3', $1, 's3')",
    )
    .bind(json!({
        "bucket": "resource-bucket",
        "region": "us-east-1",
        "endPoint": "localhost:9000",
        "useSSL": false,
        "pathStyle": true,
        "accessKey": "key",
        "secretKey": "secret"
    }))
    .execute(&db)
    .await?;

    let resp = reqwest::Client::new()
        .post(format!(
            "http://localhost:{port}/api/w/test-workspace/job_helpers/v2/polars_connection_settings"
        ))
        .header("Authorization", "Bearer SECRET_TOKEN")
        .json(&json!({ "s3_resource_path": "u/test-user/my_s3" }))
        .send()
        .await?;
    assert_eq!(resp.status(), 200, "{}", resp.text().await?);
    let body: serde_json::Value = resp.json().await?;
    assert_eq!(body["s3_bucket"], "resource-bucket", "{body}");
    Ok(())
}
