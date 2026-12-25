use sqlx::{Pool, Postgres};
use windmill_test_utils::*;

fn client() -> reqwest::Client {
    reqwest::Client::new()
}

fn authed(builder: reqwest::RequestBuilder) -> reqwest::RequestBuilder {
    builder.header("Authorization", "Bearer SECRET_TOKEN")
}

fn assert_2xx(status: u16, body: &str, endpoint: &str) {
    assert!(
        (200..300).contains(&status),
        "{endpoint} returned {status}: {body}",
    );
}

#[sqlx::test(migrations = "../migrations", fixtures("base"))]
async fn test_service_logs_2xx(db: Pool<Postgres>) -> anyhow::Result<()> {
    initialize_tracing().await;
    let server = ApiServer::start(db.clone()).await?;
    let port = server.addr.port();
    let base = format!("http://localhost:{port}/api/service_logs");

    let resp = authed(client().get(format!("{base}/list_files")))
        .send()
        .await?;
    assert_2xx(
        resp.status().as_u16(),
        &resp.text().await?,
        "GET /list_files",
    );

    Ok(())
}

/// The service logs page tells an expired file from an unreachable host by this status.
#[sqlx::test(migrations = "../migrations", fixtures("base"))]
async fn test_missing_log_file_status(db: Pool<Postgres>) -> anyhow::Result<()> {
    initialize_tracing().await;
    let server = ApiServer::start(db.clone()).await?;
    let port = server.addr.port();
    let host = format!("test-{}", uuid::Uuid::new_v4());
    let url = format!(
        "http://localhost:{port}/api/service_logs/get_log_file/{host}/{host}.log.2026-01-01-00-00"
    );

    let unreachable = authed(client().get(&url)).send().await?.status();

    let host_dir = format!(
        "{}{host}",
        *windmill_common::tracing_init::TMP_WINDMILL_LOGS_SERVICE
    );
    std::fs::create_dir_all(&host_dir)?;
    let expired = authed(client().get(&url)).send().await?.status();
    std::fs::remove_dir(&host_dir)?;

    assert_eq!((unreachable.as_u16(), expired.as_u16()), (404, 410));
    Ok(())
}
