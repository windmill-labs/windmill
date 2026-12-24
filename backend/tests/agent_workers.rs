#![cfg(all(feature = "private", feature = "agent_worker_server"))]

use serde_json::json;
use sqlx::{Pool, Postgres};
use windmill_common::{
    jobs::{JobPayload, RawCode},
    scripts::ScriptLang,
};
use windmill_test_utils::*;

fn bun_code(code: &str) -> RawCode {
    RawCode {
        hash: None,
        content: code.to_string(),
        path: None,
        language: ScriptLang::Bun,
        lock: None,
        cache_ttl: None,
        cache_ignore_s3_path: None,
        dedicated_worker: None,
        concurrency_settings: windmill_common::runnable_settings::ConcurrencySettings::default()
            .into(),
        debouncing_settings: windmill_common::runnable_settings::DebouncingSettings::default(),
        modules: None,
        tag: None,
    }
}

#[sqlx::test(fixtures("base"))]
async fn test_agent_worker_simple_script(db: Pool<Postgres>) -> anyhow::Result<()> {
    let (_client, port, _server) = init_client_agent_mode(db.clone()).await;

    let result = RunJob::from(JobPayload::Code(bun_code(
        "export function main() { return 42; }",
    )))
    .run_until_complete(&db, false, port)
    .await;

    assert!(result.success, "job should succeed");
    assert_eq!(result.json_result(), Some(json!(42)));

    Ok(())
}

#[sqlx::test(fixtures("base"))]
async fn test_agent_worker_script_with_args(db: Pool<Postgres>) -> anyhow::Result<()> {
    let (_client, port, _server) = init_client_agent_mode(db.clone()).await;

    let result = RunJob::from(JobPayload::Code(bun_code(
        "export function main(x: number, y: number) { return x + y; }",
    )))
    .arg("x", json!(10))
    .arg("y", json!(32))
    .run_until_complete(&db, false, port)
    .await;

    assert!(result.success, "job should succeed");
    assert_eq!(result.json_result(), Some(json!(42)));

    Ok(())
}

#[sqlx::test(fixtures("base"))]
async fn test_agent_worker_script_with_logs(db: Pool<Postgres>) -> anyhow::Result<()> {
    let (_client, port, _server) = init_client_agent_mode(db.clone()).await;

    let result = RunJob::from(JobPayload::Code(bun_code(
        r#"export function main() {
    console.log("hello from agent worker");
    console.log("processing step 1");
    console.log("processing step 2");
    return "done";
}"#,
    )))
    .run_until_complete(&db, false, port)
    .await;

    assert!(result.success, "job should succeed");
    assert_eq!(result.json_result(), Some(json!("done")));

    let logs = sqlx::query_scalar::<_, String>(
        "SELECT logs FROM job_logs WHERE job_id = $1 AND workspace_id = 'test-workspace'",
    )
    .bind(result.id)
    .fetch_optional(&db)
    .await?;

    let logs = logs.expect("logs should exist");
    assert!(
        logs.contains("hello from agent worker"),
        "logs should contain the printed output, got: {logs}"
    );

    Ok(())
}

#[sqlx::test(fixtures("base"))]
async fn test_agent_worker_script_failure(db: Pool<Postgres>) -> anyhow::Result<()> {
    let (_client, port, _server) = init_client_agent_mode(db.clone()).await;

    let result = RunJob::from(JobPayload::Code(bun_code(
        "export function main() { throw new Error('test error'); }",
    )))
    .run_until_complete(&db, false, port)
    .await;

    assert!(!result.success, "job should fail");

    Ok(())
}

#[sqlx::test(fixtures("base"))]
async fn test_agent_worker_complex_result(db: Pool<Postgres>) -> anyhow::Result<()> {
    let (_client, port, _server) = init_client_agent_mode(db.clone()).await;

    let result = RunJob::from(JobPayload::Code(bun_code(
        r#"export function main() {
    return {
        items: [1, 2, 3],
        metadata: { key: "value" },
        count: 3,
    };
}"#,
    )))
    .run_until_complete(&db, false, port)
    .await;

    assert!(result.success, "job should succeed");
    let json = result.json_result().unwrap();
    assert_eq!(json["items"], json!([1, 2, 3]));
    assert_eq!(json["metadata"]["key"], json!("value"));
    assert_eq!(json["count"], json!(3));

    Ok(())
}

#[sqlx::test(fixtures("base"))]
async fn test_agent_worker_token_creation(db: Pool<Postgres>) -> anyhow::Result<()> {
    let (client, _port, _server) = init_client_agent_mode(db.clone()).await;

    // client.baseurl() already includes /api
    let resp = client
        .client()
        .post(format!(
            "{}/agent_workers/create_agent_token",
            client.baseurl()
        ))
        .json(&json!({
            "worker_group": "lifecycle-test",
            "tags": ["bun", "flow", "dependency"],
            "exp": usize::MAX
        }))
        .send()
        .await?;

    assert!(
        resp.status().is_success(),
        "create_agent_token should succeed, got: {}",
        resp.status()
    );

    let token = resp.text().await?;
    let token = token.trim_matches('"');
    assert!(
        token.starts_with("jwt_agent_"),
        "token should start with jwt_agent_ prefix, got: {token}"
    );

    Ok(())
}

#[sqlx::test(fixtures("base"))]
async fn test_agent_worker_token_and_ping(db: Pool<Postgres>) -> anyhow::Result<()> {
    let (client, port, _server) = init_client_agent_mode(db.clone()).await;

    let resp = client
        .client()
        .post(format!(
            "{}/agent_workers/create_agent_token",
            client.baseurl()
        ))
        .json(&json!({
            "worker_group": "lifecycle-test",
            "tags": ["bun", "flow", "dependency"],
            "exp": usize::MAX
        }))
        .send()
        .await?;

    assert!(resp.status().is_success());
    let token = resp.text().await?;
    let token = token.trim_matches('"');

    let suffix = windmill_common::utils::create_default_worker_suffix("lifecycle-test");
    let base_url = format!("http://localhost:{port}");
    let http_client =
        windmill_common::agent_workers::build_agent_http_client(&suffix, &token, &base_url);

    // Initial ping inserts the worker record into the database
    let resp = http_client
        .client
        .post(format!("{}/api/agent_workers/update_ping", base_url))
        .json(&json!({
            "worker_instance": "test-instance",
            "ip": "127.0.0.1",
            "tags": ["bun"],
            "version": "test",
            "vcpus": 4,
            "memory": 8192,
            "ping_type": "Initial"
        }))
        .send()
        .await?;

    assert!(
        resp.status().is_success(),
        "initial ping should succeed, got: {}",
        resp.status()
    );

    // Verify the ping was recorded in the database
    let worker_count = sqlx::query_scalar::<_, i64>(
        "SELECT COUNT(*) FROM worker_ping WHERE worker_instance = 'test-instance'",
    )
    .fetch_one(&db)
    .await?;

    assert!(
        worker_count > 0,
        "worker ping should be recorded in database"
    );

    // MainLoop ping updates the existing record
    let resp = http_client
        .client
        .post(format!("{}/api/agent_workers/update_ping", base_url))
        .json(&json!({
            "tags": ["bun"],
            "vcpus": 4,
            "memory": 8192,
            "jobs_executed": 0,
            "ping_type": "MainLoop"
        }))
        .send()
        .await?;

    assert!(
        resp.status().is_success(),
        "main loop ping should succeed, got: {}",
        resp.status()
    );

    Ok(())
}

/// A `WORKER_SUFFIX` label is joined to the suffix with `_`, which base64url JWTs also
/// contain: the server must not split the bearer at the first `_`.
#[sqlx::test(fixtures("base"))]
async fn test_agent_worker_labelled_suffix_authenticates(db: Pool<Postgres>) -> anyhow::Result<()> {
    let (client, port, _server) = init_client_agent_mode(db.clone()).await;
    let token = create_agent_token(&client, "lbl-grp").await?;
    let base_url = format!("http://localhost:{port}");
    let http_client =
        windmill_common::agent_workers::build_agent_http_client("host-ab12c_1", &token, &base_url);

    let resp = http_client
        .client
        .post(format!("{base_url}/api/agent_workers/update_ping"))
        .json(&json!({
            "worker_instance": "lbl-instance",
            "ip": "127.0.0.1",
            "tags": ["bun"],
            "version": "test",
            "ping_type": "Initial"
        }))
        .send()
        .await?;
    assert!(resp.status().is_success(), "ping: {}", resp.status());

    let worker = sqlx::query_scalar::<_, String>(
        "SELECT worker FROM worker_ping WHERE worker_group = 'lbl-grp'",
    )
    .fetch_one(&db)
    .await?;
    assert_eq!(worker, "ag-lbl-grp-hostab12c_1");

    Ok(())
}

async fn create_agent_token(
    client: &windmill_api_client::Client,
    worker_group: &str,
) -> anyhow::Result<String> {
    let resp = client
        .client()
        .post(format!(
            "{}/agent_workers/create_agent_token",
            client.baseurl()
        ))
        .json(&json!({
            "worker_group": worker_group,
            "tags": ["bun"],
            "exp": usize::MAX
        }))
        .send()
        .await?;
    assert!(resp.status().is_success());
    Ok(resp.text().await?.trim_matches('"').to_string())
}

/// What an agent left behind when it registered before its worker name was normalized
/// (`ag-<group>-<a-b>`, now `ag-<group>-<ab>`): its `worker_ping` row and a job it runs.
async fn insert_pre_normalization_agent(
    db: &Pool<Postgres>,
    worker: &str,
    worker_group: &str,
) -> anyhow::Result<uuid::Uuid> {
    sqlx::query(
        "INSERT INTO worker_ping (worker_instance, worker, ip, worker_group, wm_version, ping_at)
         VALUES ('legacy-instance', $1, '127.0.0.1', $2, 'v1.721.0', now() - interval '10 minutes')",
    )
    .bind(worker)
    .bind(worker_group)
    .execute(db)
    .await?;
    let job_id = RunJob::from(JobPayload::Code(bun_code(
        "export function main() { return 1; }",
    )))
    .push(db)
    .await;
    sqlx::query(
        "UPDATE v2_job_queue SET running = true, started_at = now(), worker = $2 WHERE id = $1",
    )
    .bind(job_id)
    .bind(worker)
    .execute(db)
    .await?;
    Ok(job_id)
}

/// An agent that registered under a dashed suffix before the server normalized worker names,
/// and that never restarts (so never sends another initial ping), keeps its heartbeat and its
/// running job once the server is upgraded.
#[sqlx::test(fixtures("base"))]
async fn test_agent_worker_pre_normalization_name_is_adopted(
    db: Pool<Postgres>,
) -> anyhow::Result<()> {
    let (client, port, _server) = init_client_agent_mode(db.clone()).await;
    let token = create_agent_token(&client, "legacy-grp").await?;
    let base_url = format!("http://localhost:{port}");
    let http_client =
        windmill_common::agent_workers::build_agent_http_client("1-EnsKC", &token, &base_url);

    let legacy = "ag-legacy-grp-1-EnsKC";
    let normalized = "ag-legacy-grp-1EnsKC";
    let job_id = insert_pre_normalization_agent(&db, legacy, "legacy-grp").await?;

    let resp = http_client
        .client
        .post(format!("{base_url}/api/agent_workers/update_ping"))
        .json(&json!({ "tags": ["bun"], "jobs_executed": 3, "ping_type": "MainLoop" }))
        .send()
        .await?;
    assert!(resp.status().is_success(), "ping: {}", resp.status());

    let rows = sqlx::query_as::<_, (String, bool, Option<i32>)>(
        "SELECT worker, ping_at > now() - interval '1 minute', jobs_executed FROM worker_ping
          WHERE worker_group = 'legacy-grp'",
    )
    .fetch_all(&db)
    .await?;
    assert_eq!(
        rows,
        vec![(normalized.to_string(), true, Some(3))],
        "the legacy row is renamed and the ping lands on it"
    );

    let worker =
        sqlx::query_scalar::<_, Option<String>>("SELECT worker FROM v2_job_queue WHERE id = $1")
            .bind(job_id)
            .fetch_one(&db)
            .await?;
    assert_eq!(worker.as_deref(), Some(normalized));

    let resp = http_client
        .client
        .post(format!(
            "{base_url}/api/agent_workers/ping_job_status/{job_id}"
        ))
        .json(&json!({ "mem_peak": null, "current_mem": null }))
        .send()
        .await?;
    assert!(
        resp.status().is_success(),
        "the job held under the legacy name is still the agent's: {}",
        resp.status()
    );

    Ok(())
}

/// Legacy names are ambiguous across groups: group `x` with suffix `y-a-bc` and group `x-y`
/// with suffix `a-bc` both spell `ag-x-y-a-bc`. The row belongs to group `x-y`: a token of
/// group `x` must neither take it nor keep its rightful agent from adopting it.
#[sqlx::test(fixtures("base"))]
async fn test_agent_worker_pre_normalization_name_of_other_group_is_not_adopted(
    db: Pool<Postgres>,
) -> anyhow::Result<()> {
    let (client, port, _server) = init_client_agent_mode(db.clone()).await;
    let base_url = format!("http://localhost:{port}");
    let x = windmill_common::agent_workers::build_agent_http_client(
        "y-a-bc",
        &create_agent_token(&client, "x").await?,
        &base_url,
    );
    let x_y = windmill_common::agent_workers::build_agent_http_client(
        "a-bc",
        &create_agent_token(&client, "x-y").await?,
        &base_url,
    );

    let legacy = "ag-x-y-a-bc";
    let job_id = insert_pre_normalization_agent(&db, legacy, "x-y").await?;
    let rows = || async {
        sqlx::query_as::<_, (String, String)>(
            "SELECT worker, worker_group FROM worker_ping WHERE worker LIKE 'ag-x-%' ORDER BY worker",
        )
        .fetch_all(&db)
        .await
    };
    let job_worker = || async {
        sqlx::query_scalar::<_, Option<String>>("SELECT worker FROM v2_job_queue WHERE id = $1")
            .bind(job_id)
            .fetch_one(&db)
            .await
    };
    let ping = |c: &windmill_common::worker::HttpClient| {
        c.client
            .post(format!("{base_url}/api/agent_workers/update_ping"))
            .json(&json!({ "tags": ["bun"], "jobs_executed": 3, "ping_type": "MainLoop" }))
            .send()
    };
    let ping_job = |c: &windmill_common::worker::HttpClient| {
        c.client
            .post(format!(
                "{base_url}/api/agent_workers/ping_job_status/{job_id}"
            ))
            .json(&json!({ "mem_peak": null, "current_mem": null }))
            .send()
    };

    assert!(ping(&x).await?.status().is_success());
    assert_eq!(rows().await?, vec![(legacy.to_string(), "x-y".to_string())]);
    assert_eq!(job_worker().await?.as_deref(), Some(legacy));
    let resp = ping_job(&x).await?;
    assert!(
        !resp.status().is_success(),
        "another group's job must stay out of reach: {}",
        resp.status()
    );

    // The group-`x` miss above must not stop group `x-y`'s own agent from adopting its row.
    assert!(ping(&x_y).await?.status().is_success());
    assert_eq!(
        rows().await?,
        vec![("ag-x-y-abc".to_string(), "x-y".to_string())]
    );
    assert_eq!(job_worker().await?.as_deref(), Some("ag-x-y-abc"));
    let resp = ping_job(&x_y).await?;
    assert!(resp.status().is_success(), "{}", resp.status());

    Ok(())
}

/// An agent that restarted with the same (stable) suffix re-registered under the normalized
/// name already: its stale legacy row goes away and the jobs it still held come along. (Its
/// own group: the adoption check is cached per process, which the tests share.)
#[sqlx::test(fixtures("base"))]
async fn test_agent_worker_pre_normalization_name_after_reregistration(
    db: Pool<Postgres>,
) -> anyhow::Result<()> {
    let (client, port, _server) = init_client_agent_mode(db.clone()).await;
    let token = create_agent_token(&client, "rereg-grp").await?;
    let base_url = format!("http://localhost:{port}");
    let http_client =
        windmill_common::agent_workers::build_agent_http_client("1-EnsKC", &token, &base_url);

    let job_id = insert_pre_normalization_agent(&db, "ag-rereg-grp-1-EnsKC", "rereg-grp").await?;
    sqlx::query(
        "INSERT INTO worker_ping (worker_instance, worker, ip, worker_group, wm_version)
         VALUES ('new-instance', 'ag-rereg-grp-1EnsKC', '127.0.0.1', 'rereg-grp', 'test')",
    )
    .execute(&db)
    .await?;

    let resp = http_client
        .client
        .post(format!("{base_url}/api/agent_workers/update_ping"))
        .json(&json!({ "tags": ["bun"], "jobs_executed": 3, "ping_type": "MainLoop" }))
        .send()
        .await?;
    assert!(resp.status().is_success(), "ping: {}", resp.status());

    let rows = sqlx::query_as::<_, (String, String)>(
        "SELECT worker, worker_instance FROM worker_ping WHERE worker_group = 'rereg-grp'",
    )
    .fetch_all(&db)
    .await?;
    assert_eq!(
        rows,
        vec![(
            "ag-rereg-grp-1EnsKC".to_string(),
            "new-instance".to_string()
        )]
    );
    let worker =
        sqlx::query_scalar::<_, Option<String>>("SELECT worker FROM v2_job_queue WHERE id = $1")
            .bind(job_id)
            .fetch_one(&db)
            .await?;
    assert_eq!(worker.as_deref(), Some("ag-rereg-grp-1EnsKC"));

    Ok(())
}

/// A job started by another job is stamped `trigger_kind = job` once the live fleet decodes
/// it. An agent older than that (v1.776) cannot deserialize it and would drop the job while the
/// server holds it as running: it gets the kind it would have been stamped with instead.
#[cfg(feature = "enterprise")]
#[sqlx::test(fixtures("base"))]
async fn test_agent_worker_old_agent_gets_decodable_trigger_kind(
    db: Pool<Postgres>,
) -> anyhow::Result<()> {
    let (client, port, _server) = init_client_agent_mode(db.clone()).await;
    let base_url = format!("http://localhost:{port}");
    for (group, version, expected) in [
        ("old-grp", "v1.765.0", json!("webhook")),
        ("new-grp", "v1.915.1", json!("job")),
    ] {
        let token = create_agent_token(&client, group).await?;
        let http_client =
            windmill_common::agent_workers::build_agent_http_client("abcde", &token, &base_url);
        let resp = http_client
            .client
            .post(format!("{base_url}/api/agent_workers/update_ping"))
            .json(&json!({
                "worker_instance": "i", "ip": "127.0.0.1", "tags": ["bun"],
                "version": version, "ping_type": "Initial"
            }))
            .send()
            .await?;
        assert!(resp.status().is_success(), "ping: {}", resp.status());

        let parent = uuid::Uuid::new_v4();
        let job_id = RunJob::from(JobPayload::Code(bun_code(
            "export function main() { return 1; }",
        )))
        .push(&db)
        .await;
        sqlx::query("UPDATE v2_job SET trigger_kind = 'job', trigger = $2 WHERE id = $1")
            .bind(job_id)
            .bind(parent.to_string())
            .execute(&db)
            .await?;

        let resp = http_client
            .client
            .post(format!("{base_url}/api/agent_workers/pull_job"))
            .json(&json!(null))
            .send()
            .await?;
        assert!(resp.status().is_success(), "pull: {}", resp.status());
        let pulled: serde_json::Value = resp.json().await?;
        assert_eq!(pulled["job"]["id"], json!(job_id), "{version}");
        assert_eq!(pulled["job"]["trigger_kind"], expected, "{version}");
        let stored =
            sqlx::query_scalar::<_, String>("SELECT trigger_kind::text FROM v2_job WHERE id = $1")
                .bind(job_id)
                .fetch_one(&db)
                .await?;
        assert_eq!(stored, "job", "the job row keeps its kind");
    }
    Ok(())
}

#[sqlx::test(fixtures("base"))]
async fn test_agent_worker_multiple_jobs_sequential(db: Pool<Postgres>) -> anyhow::Result<()> {
    let (_client, port, _server) = init_client_agent_mode(db.clone()).await;

    for i in 0..3 {
        let result = RunJob::from(JobPayload::Code(bun_code(&format!(
            "export function main() {{ return {i}; }}"
        ))))
        .run_until_complete(&db, false, port)
        .await;

        assert!(result.success, "job {i} should succeed");
        assert_eq!(result.json_result(), Some(json!(i)));
    }

    Ok(())
}

/// Test the volume HTTP proxy endpoints that agent workers use.
///
/// Exercises the full volume lifecycle via HTTP:
/// 1. Configure workspace S3 storage (FilesystemStorage)
/// 2. Pre-populate a volume with a file
/// 3. POST /begin — acquire lease, get manifest
/// 4. GET /file/* — download existing file
/// 5. PUT /file/* — upload a new file
/// 6. POST /commit — finalize with stats, release lease
/// 7. Verify DB state and storage
#[cfg(feature = "parquet")]
#[sqlx::test(fixtures("base"))]
async fn test_agent_worker_volume_e2e(db: Pool<Postgres>) -> anyhow::Result<()> {
    let (client, _port, _server) = init_client_agent_mode(db.clone()).await;

    // 1. Set up filesystem-based object storage in a temp dir
    let storage_dir = tempfile::tempdir()?;
    let storage_root = storage_dir.path().to_string_lossy().to_string();

    let lfs_config = json!({
        "type": "FilesystemStorage",
        "root_path": storage_root,
        "volume_storage": "primary",
        "public_resource": null,
        "advanced_permissions": null
    });

    sqlx::query!(
        "UPDATE workspace_settings SET large_file_storage = $1 WHERE workspace_id = $2",
        lfs_config,
        "test-workspace"
    )
    .execute(&db)
    .await?;

    // 2. Pre-populate the volume with a file
    let vol_dir = storage_dir
        .path()
        .join("volumes")
        .join("test-workspace")
        .join("test-vol");
    std::fs::create_dir_all(&vol_dir)?;
    std::fs::write(vol_dir.join("hello.txt"), b"hello from volume")?;

    let base = client.baseurl();
    let http = client.client();
    let vol_base = format!("{base}/w/test-workspace/volumes/test-vol");

    // 3. POST /begin — acquire lease, get manifest + permissions
    let resp = http
        .post(format!("{vol_base}/begin"))
        .json(&json!({
            "worker_name": "test-worker-1",
            "permissioned_as": "u/test-user"
        }))
        .send()
        .await?;
    assert!(
        resp.status().is_success(),
        "begin should succeed, got: {}",
        resp.status()
    );

    let begin_body: serde_json::Value = resp.json().await?;
    assert!(
        begin_body["writable"].as_bool().unwrap(),
        "should be writable"
    );
    let manifest = begin_body["manifest"].as_object().unwrap();
    assert!(
        manifest.contains_key("hello.txt"),
        "manifest should contain hello.txt, got: {manifest:?}"
    );

    // 4. GET /file/* — download the existing file
    let resp = http
        .get(format!("{vol_base}/file/hello.txt"))
        .query(&[("worker_name", "test-worker-1")])
        .send()
        .await?;
    assert!(
        resp.status().is_success(),
        "file download should succeed, got: {}",
        resp.status()
    );
    let file_bytes = resp.bytes().await?;
    assert_eq!(
        file_bytes.as_ref(),
        b"hello from volume",
        "downloaded file content should match"
    );

    // 5. PUT /file/* — upload a new file
    let resp = http
        .put(format!("{vol_base}/file/output.txt"))
        .query(&[("worker_name", "test-worker-1")])
        .body(b"written by agent worker".to_vec())
        .send()
        .await?;
    assert!(
        resp.status().is_success(),
        "file upload should succeed, got: {}",
        resp.status()
    );

    // 6. POST /commit — finalize: report stats, release lease
    let resp = http
        .post(format!("{vol_base}/commit"))
        .json(&json!({
            "worker_name": "test-worker-1",
            "deleted_keys": [],
            "symlinks": {},
            "file_count": 2,
            "size_bytes": 39
        }))
        .send()
        .await?;
    assert!(
        resp.status().is_success(),
        "commit should succeed, got: {}",
        resp.status()
    );

    // 7. Verify volume DB row was updated
    let vol_row = sqlx::query!(
        "SELECT size_bytes, file_count, leased_by, lease_until
         FROM volume WHERE workspace_id = $1 AND name = $2",
        "test-workspace",
        "test-vol"
    )
    .fetch_optional(&db)
    .await?;

    let vol_row = vol_row.expect("volume row should exist");
    assert_eq!(vol_row.file_count, 2, "file_count should be 2");
    assert_eq!(vol_row.size_bytes, 39, "size_bytes should match");
    assert!(vol_row.leased_by.is_none(), "lease should be released");
    assert!(
        vol_row.lease_until.is_none() || vol_row.lease_until.unwrap() < chrono::Utc::now(),
        "lease_until should be cleared or in the past"
    );

    // 8. Verify the uploaded file was persisted in storage
    let output_path = vol_dir.join("output.txt");
    assert!(output_path.exists(), "output.txt should be in storage");
    let output_content = std::fs::read_to_string(&output_path)?;
    assert_eq!(output_content, "written by agent worker");

    Ok(())
}

/// Full E2E test: agent worker in HTTP mode runs a Bun script with a volume mount.
///
/// The worker pulls the job via HTTP, downloads volume files via the server-side
/// volume proxy endpoints, executes the script, and syncs changes back.
#[cfg(all(feature = "parquet", feature = "enterprise"))]
#[sqlx::test(fixtures("base"))]
async fn test_agent_worker_volume_http_worker_e2e(db: Pool<Postgres>) -> anyhow::Result<()> {
    let (_client, port, _server) = init_client_agent_mode(db.clone()).await;

    // 1. Set up filesystem-based object storage in a temp dir
    let storage_dir = tempfile::tempdir()?;
    let storage_root = storage_dir.path().to_string_lossy().to_string();

    let lfs_config = json!({
        "type": "FilesystemStorage",
        "root_path": storage_root,
        "public_resource": null,
        "advanced_permissions": null,
        "volume_storage": "primary"
    });

    sqlx::query!(
        "UPDATE workspace_settings SET large_file_storage = $1 WHERE workspace_id = $2",
        lfs_config,
        "test-workspace"
    )
    .execute(&db)
    .await?;

    // 2. Pre-populate the volume with a file
    let vol_dir = storage_dir
        .path()
        .join("volumes")
        .join("test-workspace")
        .join("test-vol");
    std::fs::create_dir_all(&vol_dir)?;
    std::fs::write(vol_dir.join("hello.txt"), b"hello from volume")?;

    // 3. Push the job, then run worker with HTTP connection (bun tag)
    let code = r#"// volume: test-vol data
import { readFileSync, writeFileSync, existsSync } from "fs";

export function main() {
    const content = readFileSync("data/hello.txt", "utf-8");
    writeFileSync("data/output.txt", "written by agent worker");
    return {
        read_content: content,
        output_exists: existsSync("data/output.txt"),
    };
}"#;

    let uuid = RunJob::from(JobPayload::Code(bun_code(code)))
        .push(&db)
        .await;
    let listener = listen_for_completed_jobs(&db).await;

    let conn = testing_http_connection_with_tags(
        port,
        vec!["bun".into(), "flow".into(), "dependency".into()],
    )
    .await;

    in_test_worker(conn, listener.find(&uuid), port).await;

    let result = completed_job(uuid, &db).await;

    assert!(result.success, "job should succeed: {:?}", result.result);
    let json = result.json_result().expect("should have JSON result");
    assert_eq!(json["read_content"], json!("hello from volume"));
    assert_eq!(json["output_exists"], json!(true));

    // 4. Verify volume DB row was updated
    let vol_row = sqlx::query!(
        "SELECT size_bytes, file_count, leased_by, lease_until
         FROM volume WHERE workspace_id = $1 AND name = $2",
        "test-workspace",
        "test-vol"
    )
    .fetch_optional(&db)
    .await?;

    let vol_row = vol_row.expect("volume row should exist");
    assert!(
        vol_row.file_count >= 2,
        "should have at least 2 files (hello.txt + output.txt), got: {}",
        vol_row.file_count
    );
    assert!(vol_row.size_bytes > 0, "size_bytes should be > 0");
    assert!(vol_row.leased_by.is_none(), "lease should be released");
    assert!(
        vol_row.lease_until.is_none() || vol_row.lease_until.unwrap() < chrono::Utc::now(),
        "lease_until should be cleared or in the past"
    );

    // 5. Verify the new file was written back to the storage
    let output_path = vol_dir.join("output.txt");
    assert!(
        output_path.exists(),
        "output.txt should be synced back to storage"
    );
    let output_content = std::fs::read_to_string(&output_path)?;
    assert_eq!(output_content, "written by agent worker");

    Ok(())
}

/// Every test that sets the fleet's minimum version holds this: tests share the process.
#[cfg(all(feature = "parquet", feature = "enterprise"))]
static FLEET_VERSION: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

#[cfg(all(feature = "parquet", feature = "enterprise"))]
struct OnDrop<F: FnMut()>(F);

#[cfg(all(feature = "parquet", feature = "enterprise"))]
impl<F: FnMut()> Drop for OnDrop<F> {
    fn drop(&mut self) {
        (self.0)()
    }
}

/// An agent worker's `volume:ro` pull takes no lease, waits for a write in progress to close,
/// and writes nothing back.
#[cfg(all(feature = "parquet", feature = "enterprise"))]
#[sqlx::test(fixtures("base"))]
async fn test_agent_worker_read_only_volume(db: Pool<Postgres>) -> anyhow::Result<()> {
    let leased_by = run_agent_read_only_volume(db, true).await?;
    assert_eq!(leased_by.as_deref(), Some("other-worker"));
    Ok(())
}

/// Until every worker marks its writes, a `volume:ro` mount pulls under the lease, and holding
/// it must not make the mount writable.
#[cfg(all(feature = "parquet", feature = "enterprise"))]
#[sqlx::test(fixtures("base"))]
async fn test_agent_worker_read_only_volume_leased(db: Pool<Postgres>) -> anyhow::Result<()> {
    let leased_by = run_agent_read_only_volume(db, false).await?;
    assert_eq!(leased_by, None, "the lease should be released");
    Ok(())
}

/// Another worker holds the volume and rewrites `hello.txt` after 3s: under a write window
/// (odd generation, lease held for an hour) when the fleet supports lease-free pulls, or as an
/// older worker would, with no window and a lease that lapses after 4s. Either way the
/// `volume:ro` job must read the rewritten file and leave nothing behind. Returns `leased_by`.
#[cfg(all(feature = "parquet", feature = "enterprise"))]
async fn run_agent_read_only_volume(
    db: Pool<Postgres>,
    fleet_supports_lease_free: bool,
) -> anyhow::Result<Option<String>> {
    use windmill_common::min_version::{MIN_VERSION, MIN_VERSION_SUPPORTS_LEASE_FREE_VOLUMES};
    let _fleet = FLEET_VERSION.lock().await;
    // Put back for the rest of the binary, panics included
    let before = MIN_VERSION.load_full();
    let _restore = OnDrop(move || MIN_VERSION.store(before.clone()));
    let mut fleet = MIN_VERSION_SUPPORTS_LEASE_FREE_VOLUMES.version().clone();
    if !fleet_supports_lease_free {
        fleet.minor -= 1;
    }
    MIN_VERSION.store(std::sync::Arc::new(fleet));

    let (_client, port, _server) = init_client_agent_mode(db.clone()).await;

    let storage_dir = tempfile::tempdir()?;
    let lfs_config = json!({
        "type": "FilesystemStorage",
        "root_path": storage_dir.path().to_string_lossy(),
        "public_resource": null,
        "advanced_permissions": null,
        "volume_storage": "primary"
    });
    sqlx::query!(
        "UPDATE workspace_settings SET large_file_storage = $1 WHERE workspace_id = 'test-workspace'",
        lfs_config,
    )
    .execute(&db)
    .await?;
    let vol_dir = storage_dir.path().join("volumes/test-workspace/test-vol");
    std::fs::create_dir_all(&vol_dir)?;
    std::fs::write(vol_dir.join("hello.txt"), b"hello from volume")?;

    let (lease_secs, generation) = if fleet_supports_lease_free {
        (3600, 1)
    } else {
        (4, 0)
    };
    sqlx::query!(
        "INSERT INTO volume (workspace_id, name, size_bytes, created_by, lease_until, leased_by, generation)
         VALUES ('test-workspace', 'test-vol', 0, 'test-user', now() + make_interval(secs => $1), 'other-worker', $2)",
        lease_secs as f64,
        generation
    )
    .execute(&db)
    .await?;
    let db_c = db.clone();
    let hello = vol_dir.join("hello.txt");
    let writer = tokio::spawn(async move {
        tokio::time::sleep(std::time::Duration::from_secs(3)).await;
        std::fs::write(&hello, b"hello after the write").unwrap();
        if fleet_supports_lease_free {
            sqlx::query!(
                "UPDATE volume SET generation = 2 WHERE workspace_id = 'test-workspace' AND name = 'test-vol'"
            )
            .execute(&db_c)
            .await?;
        }
        Ok::<_, sqlx::Error>(())
    });

    let code = r#"// volume:ro test-vol data
import { readFileSync, writeFileSync } from "fs";

export function main() {
    const content = readFileSync("data/hello.txt", "utf-8");
    writeFileSync("data/output.txt", "discarded");
    return { read_content: content };
}"#;
    let uuid = RunJob::from(JobPayload::Code(bun_code(code)))
        .push(&db)
        .await;
    let listener = listen_for_completed_jobs(&db).await;
    let conn = testing_http_connection_with_tags(
        port,
        vec!["bun".into(), "flow".into(), "dependency".into()],
    )
    .await;
    in_test_worker(conn, listener.find(&uuid), port).await;
    writer.await??;

    let result = completed_job(uuid, &db).await;
    assert!(result.success, "job should succeed: {:?}", result.result);
    assert_eq!(
        result.json_result().unwrap()["read_content"],
        json!("hello after the write"),
        "the pull must wait for the other worker's write"
    );
    assert!(
        !vol_dir.join("output.txt").exists(),
        "a read-only mount must not write back"
    );
    Ok(sqlx::query_scalar!(
        "SELECT leased_by FROM volume WHERE workspace_id = 'test-workspace' AND name = 'test-vol'"
    )
    .fetch_one(&db)
    .await?)
}

/// Test the volume release endpoint (error/cancel path).
#[cfg(feature = "parquet")]
#[sqlx::test(fixtures("base"))]
async fn test_agent_worker_volume_release(db: Pool<Postgres>) -> anyhow::Result<()> {
    let (client, _port, _server) = init_client_agent_mode(db.clone()).await;

    // Set up filesystem storage
    let storage_dir = tempfile::tempdir()?;
    let storage_root = storage_dir.path().to_string_lossy().to_string();
    let lfs_config = json!({
        "type": "FilesystemStorage",
        "root_path": storage_root,
        "volume_storage": "primary",
        "public_resource": null,
        "advanced_permissions": null
    });
    sqlx::query!(
        "UPDATE workspace_settings SET large_file_storage = $1 WHERE workspace_id = $2",
        lfs_config,
        "test-workspace"
    )
    .execute(&db)
    .await?;

    let base = client.baseurl();
    let http = client.client();
    let vol_base = format!("{base}/w/test-workspace/volumes/test-vol");

    // Begin (acquire lease)
    let resp = http
        .post(format!("{vol_base}/begin"))
        .json(&json!({
            "worker_name": "test-worker-2",
            "permissioned_as": "u/test-user"
        }))
        .send()
        .await?;
    assert!(resp.status().is_success(), "begin should succeed");

    // Verify lease is held
    let leased = sqlx::query_scalar!(
        "SELECT leased_by FROM volume WHERE workspace_id = $1 AND name = $2",
        "test-workspace",
        "test-vol"
    )
    .fetch_optional(&db)
    .await?
    .flatten();
    assert_eq!(leased.as_deref(), Some("u/test-user/test-worker-2"));

    // Release without commit (simulating error path)
    let resp = http
        .post(format!("{vol_base}/release"))
        .json(&json!({ "worker_name": "test-worker-2" }))
        .send()
        .await?;
    assert!(resp.status().is_success(), "release should succeed");

    // Verify lease is cleared
    let leased = sqlx::query_scalar!(
        "SELECT leased_by FROM volume WHERE workspace_id = $1 AND name = $2",
        "test-workspace",
        "test-vol"
    )
    .fetch_optional(&db)
    .await?
    .flatten();
    assert!(leased.is_none(), "lease should be released");

    Ok(())
}
