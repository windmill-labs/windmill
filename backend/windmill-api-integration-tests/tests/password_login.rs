#![cfg(feature = "private")]

use serde_json::json;
use sqlx::{Pool, Postgres};

use windmill_test_utils::*;

#[sqlx::test(migrations = "../migrations", fixtures("base"))]
async fn wrong_password_keeps_its_audit_row(db: Pool<Postgres>) -> anyhow::Result<()> {
    initialize_tracing().await;
    ensure_today_audit_partition(&db).await;
    let server = ApiServer::start(db.clone()).await?;
    let base = format!("http://localhost:{}/api", server.addr.port());

    let resp = reqwest::Client::new()
        .post(format!("{base}/auth/login"))
        .json(&json!({"email": "test2@windmill.dev", "password": "not-the-password"}))
        .send()
        .await?;
    assert_eq!(resp.status(), 400);

    let rows: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM audit_partitioned \
         WHERE operation = 'users.login_failure' AND email = 'test2@windmill.dev'",
    )
    .fetch_one(&db)
    .await?;
    assert_eq!(rows, 1);
    Ok(())
}
