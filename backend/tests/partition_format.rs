//! A partition `format=` chrono cannot render fails the job that carries it, and the worker
//! goes on to run the next job.

#![cfg(feature = "private")]

use futures::StreamExt;
use sqlx::{Pool, Postgres};
use windmill_common::jobs::JobPayload;
use windmill_common::scripts::{ScriptHash, ScriptLang};
use windmill_test_utils::{
    completed_job, in_test_worker, initialize_tracing, listen_for_completed_jobs, ApiServer, RunJob,
};

const WS: &str = "test-workspace";

async fn seed_bash_script(db: &Pool<Postgres>, path: &str, hash: i64, content: &str) {
    sqlx::query(
        "INSERT INTO script (workspace_id, hash, path, summary, description, content,
                             created_by, language, lock)
         VALUES ($1, $2, $3, '', '', $4, 'test-user', 'bash', '')",
    )
    .bind(WS)
    .bind(hash)
    .bind(path)
    .bind(content)
    .execute(db)
    .await
    .unwrap();
}

fn deployed(path: &str, hash: i64) -> JobPayload {
    JobPayload::ScriptHash {
        path: path.to_string(),
        hash: ScriptHash(hash),
        cache_ttl: None,
        cache_ignore_s3_path: None,
        dedicated_worker: None,
        language: ScriptLang::Bash,
        priority: None,
        apply_preprocessor: false,
        concurrency_settings: Default::default(),
        debouncing_settings: Default::default(),
        labels: None,
        job_token_scopes: None,
    }
}

#[sqlx::test(fixtures("base"))]
async fn unrenderable_partition_format_fails_only_its_job(
    db: Pool<Postgres>,
) -> anyhow::Result<()> {
    initialize_tracing().await;
    let server = ApiServer::start(db.clone()).await?;
    let port = server.addr.port();

    // Written directly: deploying it is refused by the annotation check.
    seed_bash_script(
        &db,
        "u/test-user/bad_format",
        7_301_001,
        "# partitioned daily format=\"%Q\"\necho unreachable",
    )
    .await;
    seed_bash_script(&db, "u/test-user/next", 7_301_002, "echo next").await;

    let bad = RunJob::from(deployed("u/test-user/bad_format", 7_301_001))
        .push(&db)
        .await;
    let next = RunJob::from(deployed("u/test-user/next", 7_301_002))
        .push(&db)
        .await;

    let mut completed = listen_for_completed_jobs(&db).await;
    in_test_worker(
        &db,
        async {
            let mut seen = 0;
            while seen < 2 {
                let id = completed.next().await.expect("completion stream ended");
                if id == bad || id == next {
                    seen += 1;
                }
            }
        },
        port,
    )
    .await;

    let bad = completed_job(bad, &db).await;
    assert!(!bad.success);
    let result = bad.json_result().unwrap().to_string();
    assert!(
        result.contains("invalid partition format"),
        "unexpected result: {result}"
    );
    assert!(completed_job(next, &db).await.success);
    Ok(())
}
