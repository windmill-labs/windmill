#[cfg(all(feature = "private", feature = "enterprise"))]
mod dedicated_worker_tests {
    use serde_json::json;
    use serial_test::serial;
    use sqlx::{Pool, Postgres};
    use windmill_common::jobs::JobPayload;
    use windmill_common::worker::WorkspacedPath;
    use windmill_test_utils::*;

    pub async fn initialize_tracing() {
        use std::sync::Once;
        static ONCE: Once = Once::new();
        ONCE.call_once(|| {
            let _ = windmill_common::tracing_init::initialize_tracing(
                "test",
                &windmill_common::utils::Mode::Standalone,
                "test",
            );
        });
    }

    fn wp(workspace: &str, path: &str) -> WorkspacedPath {
        WorkspacedPath { workspace_id: workspace.to_string(), path: path.to_string() }
    }

    /// Waits on one listener for every job: the jobs may complete in any order, and a listener
    /// opened after one completes never sees that notification.
    async fn wait_for_all(
        mut listener: impl futures::Stream<Item = uuid::Uuid> + Unpin,
        jobs: &[uuid::Uuid],
    ) {
        use futures::StreamExt;
        let mut pending: std::collections::HashSet<_> = jobs.iter().copied().collect();
        while !pending.is_empty() {
            let id = listener.next().await.expect("completed job listener ended");
            pending.remove(&id);
        }
    }

    /// Assert that a completed job (or any descendant job) was executed
    /// by a dedicated worker process with the expected mode by checking job logs
    /// for the "dedicated worker {mode}:" prefix.
    /// Recurses through all descendants (children, grandchildren, etc.) to handle
    /// nested flow structures like branches and loops.
    async fn assert_ran_on_dedicated_worker(
        db: &Pool<Postgres>,
        job_id: uuid::Uuid,
        expected_mode: &str,
    ) {
        let marker = format!("dedicated worker {expected_mode}:");

        // BFS through job tree to find any descendant with the marker
        let mut queue = vec![job_id];
        let mut all_logs = Vec::new();

        while let Some(id) = queue.pop() {
            let logs: Option<String> =
                sqlx::query_scalar("SELECT logs FROM job_logs WHERE job_id = $1")
                    .bind(id)
                    .fetch_optional(db)
                    .await
                    .unwrap()
                    .flatten();

            if let Some(ref l) = logs {
                if l.contains(&marker) {
                    return;
                }
            }
            all_logs.push((id, logs));

            let child_ids: Vec<uuid::Uuid> =
                sqlx::query_scalar("SELECT id FROM v2_job WHERE parent_job = $1")
                    .bind(id)
                    .fetch_all(db)
                    .await
                    .unwrap();
            queue.extend(child_ids);
        }

        panic!(
            "No job in tree had '{marker}' in logs. All logs: {:?}",
            all_logs,
        );
    }

    /// Test a dedicated flow with a single inline RawScript bun step.
    /// This is the regression test for the "Script not found" bug.
    #[sqlx::test(fixtures("base", "dedicated_flows"))]
    #[serial]
    async fn test_dedicated_flow_rawscript(db: Pool<Postgres>) -> anyhow::Result<()> {
        initialize_tracing().await;
        let server = ApiServer::start(db.clone()).await?;
        let port = server.addr.port();

        let uuid = RunJob::from(JobPayload::Flow {
            path: "f/system/dedicated_rawscript_flow".to_string(),
            dedicated_worker: Some(true),
            apply_preprocessor: false,
            labels: None,
            version: 3000000000000001,
            job_token_scopes: None,
        })
        .arg("x", json!(5))
        .push(&db)
        .await;

        let listener = listen_for_completed_jobs(&db).await;
        in_test_worker_dedicated(
            db.clone(),
            listener.find(&uuid),
            port,
            vec![wp(
                "test-workspace",
                "flow/f/system/dedicated_rawscript_flow",
            )],
        )
        .await;

        let job = completed_job(uuid, &db).await;
        assert_eq!(job.json_result().unwrap(), json!(15));
        assert_ran_on_dedicated_worker(&db, uuid, "bun").await;
        Ok(())
    }

    /// A flow named in a worker's config that does not enable dedicated_worker gets no
    /// subprocesses: only admins can enable it, and its steps would start with an admin token.
    #[sqlx::test(fixtures("base", "dedicated_flows"))]
    #[serial]
    async fn test_dedicated_flow_requires_flag(db: Pool<Postgres>) -> anyhow::Result<()> {
        initialize_tracing().await;
        let server = ApiServer::start(db.clone()).await?;
        let port = server.addr.port();
        let path = "f/system/dedicated_rawscript_flow";
        sqlx::query("UPDATE flow SET dedicated_worker = NULL WHERE path = $1")
            .bind(path)
            .execute(&db)
            .await?;
        let uuid = RunJob::from(JobPayload::Flow {
            path: path.to_string(),
            dedicated_worker: Some(true),
            apply_preprocessor: false,
            labels: None,
            version: 3000000000000001,
            job_token_scopes: None,
        })
        .arg("x", json!(5))
        .push(&db)
        .await;
        let listener = listen_for_completed_jobs(&db).await;
        in_test_worker_dedicated(
            db.clone(),
            listener.find(&uuid),
            port,
            vec![wp("test-workspace", &format!("flow/{path}"))],
        )
        .await;
        let job = completed_job(uuid, &db).await;
        assert_eq!(job.json_result().unwrap(), json!(15));
        let on_dedicated: bool = sqlx::query_scalar(
            "SELECT EXISTS (SELECT 1 FROM job_logs l JOIN v2_job j ON j.id = l.job_id
             WHERE j.parent_job = $1 AND l.logs LIKE '%dedicated worker bun:%')",
        )
        .bind(uuid)
        .fetch_one(&db)
        .await?;
        assert!(!on_dedicated);
        Ok(())
    }

    /// Test a dedicated flow with a Script step referencing an external workspace script.
    #[sqlx::test(fixtures("base", "dedicated_flows"))]
    #[serial]
    async fn test_dedicated_flow_workspace_script(db: Pool<Postgres>) -> anyhow::Result<()> {
        initialize_tracing().await;
        let server = ApiServer::start(db.clone()).await?;
        let port = server.addr.port();

        let uuid = RunJob::from(JobPayload::Flow {
            path: "f/system/dedicated_script_flow".to_string(),
            dedicated_worker: Some(true),
            apply_preprocessor: false,
            labels: None,
            version: 3000000000000002,
            job_token_scopes: None,
        })
        .arg("x", json!(7))
        .push(&db)
        .await;

        let listener = listen_for_completed_jobs(&db).await;
        // Need both the flow tag (for parent job) and the script tag (for step job)
        in_test_worker_dedicated(
            db.clone(),
            listener.find(&uuid),
            port,
            vec![
                wp("test-workspace", "flow/f/system/dedicated_script_flow"),
                wp("test-workspace", "f/system/dedicated_double"),
            ],
        )
        .await;

        let job = completed_job(uuid, &db).await;
        assert_eq!(job.json_result().unwrap(), json!(14));
        assert_ran_on_dedicated_worker(&db, uuid, "bun").await;
        Ok(())
    }

    /// Test a dedicated flow with multiple inline RawScript steps.
    /// Validates that each step gets its own wrapper key and no collisions occur.
    #[sqlx::test(fixtures("base", "dedicated_flows"))]
    #[serial]
    async fn test_dedicated_flow_multiple_steps(db: Pool<Postgres>) -> anyhow::Result<()> {
        initialize_tracing().await;
        let server = ApiServer::start(db.clone()).await?;
        let port = server.addr.port();

        let uuid = RunJob::from(JobPayload::Flow {
            path: "f/system/dedicated_multi_step_flow".to_string(),
            dedicated_worker: Some(true),
            apply_preprocessor: false,
            labels: None,
            version: 3000000000000003,
            job_token_scopes: None,
        })
        .arg("x", json!(5))
        .push(&db)
        .await;

        let listener = listen_for_completed_jobs(&db).await;
        in_test_worker_dedicated(
            db.clone(),
            listener.find(&uuid),
            port,
            vec![wp(
                "test-workspace",
                "flow/f/system/dedicated_multi_step_flow",
            )],
        )
        .await;

        let job = completed_job(uuid, &db).await;
        assert_eq!(job.json_result().unwrap(), json!(18));
        assert_ran_on_dedicated_worker(&db, uuid, "bun").await;
        Ok(())
    }

    /// Test a standalone dedicated script (not in a flow).
    #[sqlx::test(fixtures("base", "dedicated_flows"))]
    #[serial]
    async fn test_dedicated_standalone_script(db: Pool<Postgres>) -> anyhow::Result<()> {
        initialize_tracing().await;
        let server = ApiServer::start(db.clone()).await?;
        let port = server.addr.port();

        let uuid = RunJob::from(JobPayload::ScriptHash {
            hash: windmill_common::scripts::ScriptHash(300001),
            path: "f/system/dedicated_double".to_string(),
            cache_ttl: None,
            cache_ignore_s3_path: None,
            dedicated_worker: Some(true),
            language: windmill_common::scripts::ScriptLang::Bun,
            priority: None,
            apply_preprocessor: false,
            labels: None,
            concurrency_settings: windmill_common::runnable_settings::ConcurrencySettings::default(
            ),
            debouncing_settings: windmill_common::runnable_settings::DebouncingSettings::default(),
            job_token_scopes: None,
        })
        .arg("x", json!(21))
        .push(&db)
        .await;

        let listener = listen_for_completed_jobs(&db).await;
        in_test_worker_dedicated(
            db.clone(),
            listener.find(&uuid),
            port,
            vec![wp("test-workspace", "f/system/dedicated_double")],
        )
        .await;

        let job = completed_job(uuid, &db).await;
        assert_eq!(job.json_result().unwrap(), json!(42));
        assert_ran_on_dedicated_worker(&db, uuid, "bun").await;
        Ok(())
    }

    /// A group set up by the DEDICATED_WORKER env variable may have no config row: its workers
    /// must still be told to reload when a dedicated script is deployed.
    #[sqlx::test(fixtures("base", "dedicated_flows"))]
    #[serial]
    async fn test_dedicated_deploy_notifies_group_without_config(
        db: Pool<Postgres>,
    ) -> anyhow::Result<()> {
        initialize_tracing().await;
        let server = ApiServer::start(db.clone()).await?;
        let port = server.addr.port();
        let group = format!("worker__{}", *windmill_common::worker::WORKER_GROUP);

        let deploy = async {
            // The harness configures its worker through a row: drop it once it has been read.
            let warm_up = RunJob::from(JobPayload::Noop).push(&db).await;
            while !sqlx::query_scalar::<_, bool>(
                "SELECT EXISTS (SELECT 1 FROM v2_job_completed WHERE id = $1)",
            )
            .bind(warm_up)
            .fetch_one(&db)
            .await
            .unwrap()
            {
                tokio::time::sleep(std::time::Duration::from_millis(100)).await;
            }
            sqlx::query("DELETE FROM config WHERE name = $1")
                .bind(&group)
                .execute(&db)
                .await
                .unwrap();
            sqlx::query("DELETE FROM notify_event")
                .execute(&db)
                .await
                .unwrap();

            RunJob::from(JobPayload::Dependencies {
                path: "f/system/dedicated_double".to_string(),
                hash: windmill_common::scripts::ScriptHash(300001),
                language: windmill_common::scripts::ScriptLang::Bun,
                debouncing_settings: Default::default(),
                dedicated_worker: Some(true),
            })
            .push(&db)
            .await;
            loop {
                let notified: bool = sqlx::query_scalar(
                    "SELECT EXISTS (SELECT 1 FROM notify_event
                     WHERE channel = 'notify_config_change' AND payload = $1)",
                )
                .bind(&group)
                .fetch_one(&db)
                .await
                .unwrap();
                if notified {
                    break;
                }
                tokio::time::sleep(std::time::Duration::from_millis(100)).await;
            }
        };
        in_test_worker_dedicated(
            db.clone(),
            tokio::time::timeout(std::time::Duration::from_secs(60), deploy),
            port,
            vec![wp("test-workspace", "f/system/dedicated_double")],
        )
        .await
        .expect("the worker group was not told to reload");
        Ok(())
    }

    /// Test runner groups: two scripts sharing a workspace dependency are auto-grouped
    /// into a single runner process. Both should execute correctly.
    #[sqlx::test(fixtures("base", "dedicated_flows"))]
    #[serial]
    async fn test_dedicated_runner_group(db: Pool<Postgres>) -> anyhow::Result<()> {
        initialize_tracing().await;
        let server = ApiServer::start(db.clone()).await?;
        let port = server.addr.port();

        let uuid_a = RunJob::from(JobPayload::ScriptHash {
            hash: windmill_common::scripts::ScriptHash(300010),
            path: "f/system/rg_script_a".to_string(),
            cache_ttl: None,
            cache_ignore_s3_path: None,
            dedicated_worker: Some(true),
            language: windmill_common::scripts::ScriptLang::Bun,
            priority: None,
            apply_preprocessor: false,
            labels: None,
            concurrency_settings: windmill_common::runnable_settings::ConcurrencySettings::default(
            ),
            debouncing_settings: windmill_common::runnable_settings::DebouncingSettings::default(),
            job_token_scopes: None,
        })
        .arg("x", json!(5))
        .push(&db)
        .await;

        let uuid_b = RunJob::from(JobPayload::ScriptHash {
            hash: windmill_common::scripts::ScriptHash(300011),
            path: "f/system/rg_script_b".to_string(),
            cache_ttl: None,
            cache_ignore_s3_path: None,
            dedicated_worker: Some(true),
            language: windmill_common::scripts::ScriptLang::Bun,
            priority: None,
            apply_preprocessor: false,
            labels: None,
            concurrency_settings: windmill_common::runnable_settings::ConcurrencySettings::default(
            ),
            debouncing_settings: windmill_common::runnable_settings::DebouncingSettings::default(),
            job_token_scopes: None,
        })
        .arg("x", json!(5))
        .push(&db)
        .await;

        let listener = listen_for_completed_jobs(&db).await;
        in_test_worker_dedicated(
            db.clone(),
            async {
                wait_for_all(listener, &[uuid_a, uuid_b]).await;
            },
            port,
            vec![
                wp("test-workspace", "f/system/rg_script_a"),
                wp("test-workspace", "f/system/rg_script_b"),
            ],
        )
        .await;

        let job_a = completed_job(uuid_a, &db).await;
        let job_b = completed_job(uuid_b, &db).await;
        assert_eq!(job_a.json_result().unwrap(), json!(105));
        assert_eq!(job_b.json_result().unwrap(), json!(205));
        assert_ran_on_dedicated_worker(&db, uuid_a, "bun").await;
        assert_ran_on_dedicated_worker(&db, uuid_b, "bun").await;
        Ok(())
    }

    /// Test flow runners: a squashed for-loop spawns dedicated subprocesses.
    #[sqlx::test(fixtures("base", "dedicated_flows"))]
    #[serial]
    async fn test_dedicated_flow_runners(db: Pool<Postgres>) -> anyhow::Result<()> {
        initialize_tracing().await;
        // Reset dedicated_workers in WORKER_CONFIG to avoid pollution from previous tests.
        {
            let mut wc = (**windmill_common::worker::WORKER_CONFIG.load()).clone();
            wc.dedicated_worker = None;
            wc.dedicated_workers = None;
            wc.worker_tags = windmill_common::worker::DEFAULT_TAGS.clone();
            wc.priority_tags_sorted = vec![windmill_common::worker::PriorityTags {
                priority: 0,
                tags: wc.worker_tags.clone(),
            }];
            windmill_common::worker::store_suspended_pull_query(&wc).await;
            windmill_common::worker::store_pull_query(&wc).await;
            windmill_common::worker::WORKER_CONFIG.store(std::sync::Arc::new(wc));
        }
        let server = ApiServer::start(db.clone()).await?;
        let port = server.addr.port();

        let job = in_test_worker(
            db.clone(),
            async {
                RunJob::from(JobPayload::Flow {
                    path: "f/system/dedicated_flow_runners".to_string(),
                    dedicated_worker: None,
                    apply_preprocessor: false,
                    labels: None,
                    version: 3000000000000004,
                    job_token_scopes: None,
                })
                .run_until_complete(&db, false, port)
                .await
            },
            port,
        )
        .await;

        // for-loop over [1, 2, 3], each * 10 = [10, 20, 30]
        assert_eq!(job.json_result().unwrap(), json!([10, 20, 30]));
        // Verify the loop iterations ran on dedicated worker subprocesses
        assert_ran_on_dedicated_worker(&db, job.id, "bun").await;
        Ok(())
    }

    /// Test a dedicated flow with a Deno inline RawScript step.
    #[sqlx::test(fixtures("base", "dedicated_flows"))]
    #[serial]
    async fn test_dedicated_flow_deno(db: Pool<Postgres>) -> anyhow::Result<()> {
        initialize_tracing().await;
        let server = ApiServer::start(db.clone()).await?;
        let port = server.addr.port();

        let uuid = RunJob::from(JobPayload::Flow {
            path: "f/system/dedicated_deno_flow".to_string(),
            dedicated_worker: Some(true),
            apply_preprocessor: false,
            labels: None,
            version: 3000000000000005,
            job_token_scopes: None,
        })
        .arg("x", json!(5))
        .push(&db)
        .await;

        let listener = listen_for_completed_jobs(&db).await;
        in_test_worker_dedicated(
            db.clone(),
            listener.find(&uuid),
            port,
            vec![wp("test-workspace", "flow/f/system/dedicated_deno_flow")],
        )
        .await;

        let job = completed_job(uuid, &db).await;
        assert_eq!(job.json_result().unwrap(), json!(105));
        assert_ran_on_dedicated_worker(&db, uuid, "deno").await;
        Ok(())
    }

    /// Test a dedicated flow with a Python inline RawScript step.
    #[cfg(feature = "python")]
    #[sqlx::test(fixtures("base", "dedicated_flows"))]
    #[serial]
    async fn test_dedicated_flow_python(db: Pool<Postgres>) -> anyhow::Result<()> {
        initialize_tracing().await;
        let server = ApiServer::start(db.clone()).await?;
        let port = server.addr.port();

        let uuid = RunJob::from(JobPayload::Flow {
            path: "f/system/dedicated_python_flow".to_string(),
            dedicated_worker: Some(true),
            apply_preprocessor: false,
            labels: None,
            version: 3000000000000006,
            job_token_scopes: None,
        })
        .arg("x", json!(5))
        .push(&db)
        .await;

        let listener = listen_for_completed_jobs(&db).await;
        in_test_worker_dedicated(
            db.clone(),
            listener.find(&uuid),
            port,
            vec![wp("test-workspace", "flow/f/system/dedicated_python_flow")],
        )
        .await;

        let job = completed_job(uuid, &db).await;
        assert_eq!(job.json_result().unwrap(), json!(105));
        assert_ran_on_dedicated_worker(&db, uuid, "python").await;
        Ok(())
    }

    /// Test a dedicated flow with a Bunnative (//native) inline RawScript step.
    /// Bunnative uses the V8 PrewarmedIsolate path instead of a subprocess wrapper.
    #[cfg(feature = "deno_core")]
    #[sqlx::test(fixtures("base", "dedicated_flows"))]
    #[serial]
    async fn test_dedicated_flow_bunnative(db: Pool<Postgres>) -> anyhow::Result<()> {
        initialize_tracing().await;
        let server = ApiServer::start(db.clone()).await?;
        let port = server.addr.port();

        let uuid = RunJob::from(JobPayload::Flow {
            path: "f/system/dedicated_bunnative_flow".to_string(),
            dedicated_worker: Some(true),
            apply_preprocessor: false,
            labels: None,
            version: 3000000000000007,
            job_token_scopes: None,
        })
        .arg("x", json!(5))
        .push(&db)
        .await;

        let listener = listen_for_completed_jobs(&db).await;
        in_test_worker_dedicated(
            db.clone(),
            listener.find(&uuid),
            port,
            vec![wp(
                "test-workspace",
                "flow/f/system/dedicated_bunnative_flow",
            )],
        )
        .await;

        let job = completed_job(uuid, &db).await;
        assert_eq!(job.json_result().unwrap(), json!(105));
        assert_ran_on_dedicated_worker(&db, uuid, "nativets").await;
        Ok(())
    }

    /// Test a dedicated flow with a Bun script using the //nodejs annotation.
    /// Validates that the annotation routes execution through Node.js instead of Bun.
    #[sqlx::test(fixtures("base", "dedicated_flows"))]
    #[serial]
    async fn test_dedicated_flow_bun_nodejs(db: Pool<Postgres>) -> anyhow::Result<()> {
        initialize_tracing().await;
        let server = ApiServer::start(db.clone()).await?;
        let port = server.addr.port();

        let uuid = RunJob::from(JobPayload::Flow {
            path: "f/system/dedicated_nodejs_flow".to_string(),
            dedicated_worker: Some(true),
            apply_preprocessor: false,
            labels: None,
            version: 3000000000000008,
            job_token_scopes: None,
        })
        .arg("x", json!(5))
        .push(&db)
        .await;

        let listener = listen_for_completed_jobs(&db).await;
        in_test_worker_dedicated(
            db.clone(),
            listener.find(&uuid),
            port,
            vec![wp("test-workspace", "flow/f/system/dedicated_nodejs_flow")],
        )
        .await;

        let job = completed_job(uuid, &db).await;
        assert_eq!(job.json_result().unwrap(), json!(105));
        assert_ran_on_dedicated_worker(&db, uuid, "nodejs").await;
        Ok(())
    }

    /// Test that two dedicated flows with conflicting step IDs (both "a") are correctly
    /// disambiguated via runnable_path-based lookup (not step ID).
    #[sqlx::test(fixtures("base", "dedicated_flows"))]
    #[serial]
    async fn test_dedicated_flow_conflicting_step_ids(db: Pool<Postgres>) -> anyhow::Result<()> {
        initialize_tracing().await;
        let server = ApiServer::start(db.clone()).await?;
        let port = server.addr.port();

        let uuid_a = RunJob::from(JobPayload::Flow {
            path: "f/system/conflict_flow_a".to_string(),
            dedicated_worker: Some(true),
            apply_preprocessor: false,
            labels: None,
            version: 3000000000000009,
            job_token_scopes: None,
        })
        .arg("x", json!(5))
        .push(&db)
        .await;

        let uuid_b = RunJob::from(JobPayload::Flow {
            path: "f/system/conflict_flow_b".to_string(),
            dedicated_worker: Some(true),
            apply_preprocessor: false,
            labels: None,
            version: 3000000000000010,
            job_token_scopes: None,
        })
        .arg("x", json!(5))
        .push(&db)
        .await;

        let listener = listen_for_completed_jobs(&db).await;
        in_test_worker_dedicated(
            db.clone(),
            async {
                wait_for_all(listener, &[uuid_a, uuid_b]).await;
            },
            port,
            vec![
                wp("test-workspace", "flow/f/system/conflict_flow_a"),
                wp("test-workspace", "flow/f/system/conflict_flow_b"),
            ],
        )
        .await;

        let job_a = completed_job(uuid_a, &db).await;
        let job_b = completed_job(uuid_b, &db).await;
        // Flow A: x + 1000 = 1005, Flow B: x + 2000 = 2005
        assert_eq!(job_a.json_result().unwrap(), json!(1005));
        assert_eq!(job_b.json_result().unwrap(), json!(2005));
        assert_ran_on_dedicated_worker(&db, uuid_a, "bun").await;
        assert_ran_on_dedicated_worker(&db, uuid_b, "bun").await;
        Ok(())
    }

    /// Test that a dedicated worker script with a preprocessor function works correctly.
    /// The preprocessor doubles x, then main adds 100: preprocessor(5) → {x:10}, main(10) → 110.
    #[sqlx::test(fixtures("base", "dedicated_flows"))]
    #[serial]
    async fn test_dedicated_preprocessor(db: Pool<Postgres>) -> anyhow::Result<()> {
        initialize_tracing().await;
        let server = ApiServer::start(db.clone()).await?;
        let port = server.addr.port();

        let uuid = RunJob::from(JobPayload::ScriptHash {
            hash: windmill_common::scripts::ScriptHash(300030),
            path: "f/system/preprocess_script".to_string(),
            cache_ttl: None,
            cache_ignore_s3_path: None,
            dedicated_worker: Some(true),
            language: windmill_common::scripts::ScriptLang::Bun,
            priority: None,
            apply_preprocessor: true,
            labels: None,
            concurrency_settings: windmill_common::runnable_settings::ConcurrencySettings::default(
            ),
            debouncing_settings: windmill_common::runnable_settings::DebouncingSettings::default(),
            job_token_scopes: None,
        })
        .arg("x", json!(5))
        .push(&db)
        .await;

        let listener = listen_for_completed_jobs(&db).await;
        in_test_worker_dedicated(
            db.clone(),
            listener.find(&uuid),
            port,
            vec![wp("test-workspace", "f/system/preprocess_script")],
        )
        .await;

        let job = completed_job(uuid, &db).await;
        // preprocessor(5) → {x: 10}, main(10) → 110
        assert_eq!(job.json_result().unwrap(), json!(110));
        assert_ran_on_dedicated_worker(&db, uuid, "bun").await;

        // Verify preprocessed flag was set
        let preprocessed: Option<bool> =
            sqlx::query_scalar("SELECT preprocessed FROM v2_job WHERE id = $1")
                .bind(uuid)
                .fetch_one(&db)
                .await
                .unwrap();
        assert_eq!(preprocessed, Some(true));

        Ok(())
    }

    /// Test that a flow's Script step referencing a standalone dedicated script
    /// correctly routes through the standalone worker (first-registered-wins collision).
    /// Both the flow and the script are configured as dedicated workers.
    /// The standalone dedicated_double worker handles the job from both contexts.
    #[sqlx::test(fixtures("base", "dedicated_flows"))]
    #[serial]
    async fn test_dedicated_flow_script_standalone_conflict(
        db: Pool<Postgres>,
    ) -> anyhow::Result<()> {
        initialize_tracing().await;
        let server = ApiServer::start(db.clone()).await?;
        let port = server.addr.port();

        // Run as standalone script first
        let uuid_standalone = RunJob::from(JobPayload::ScriptHash {
            hash: windmill_common::scripts::ScriptHash(300001),
            path: "f/system/dedicated_double".to_string(),
            cache_ttl: None,
            cache_ignore_s3_path: None,
            dedicated_worker: Some(true),
            language: windmill_common::scripts::ScriptLang::Bun,
            priority: None,
            apply_preprocessor: false,
            labels: None,
            concurrency_settings: windmill_common::runnable_settings::ConcurrencySettings::default(
            ),
            debouncing_settings: windmill_common::runnable_settings::DebouncingSettings::default(),
            job_token_scopes: None,
        })
        .arg("x", json!(7))
        .push(&db)
        .await;

        // Run via flow that references the same script
        let uuid_flow = RunJob::from(JobPayload::Flow {
            path: "f/system/dedicated_conflict_standalone_flow".to_string(),
            dedicated_worker: Some(true),
            apply_preprocessor: false,
            labels: None,
            version: 3000000000000011,
            job_token_scopes: None,
        })
        .arg("x", json!(7))
        .push(&db)
        .await;

        let listener = listen_for_completed_jobs(&db).await;
        in_test_worker_dedicated(
            db.clone(),
            async {
                wait_for_all(listener, &[uuid_standalone, uuid_flow]).await;
            },
            port,
            vec![
                wp("test-workspace", "f/system/dedicated_double"),
                wp(
                    "test-workspace",
                    "flow/f/system/dedicated_conflict_standalone_flow",
                ),
            ],
        )
        .await;

        let job_standalone = completed_job(uuid_standalone, &db).await;
        let job_flow = completed_job(uuid_flow, &db).await;
        // Both should compute x * 2 = 14
        assert_eq!(job_standalone.json_result().unwrap(), json!(14));
        assert_eq!(job_flow.json_result().unwrap(), json!(14));
        assert_ran_on_dedicated_worker(&db, uuid_standalone, "bun").await;
        assert_ran_on_dedicated_worker(&db, uuid_flow, "bun").await;
        Ok(())
    }

    /// Test a dedicated flow with mixed languages: bun step (dedicated) + bash step (normal).
    /// The bash step should fall back to normal execution while the bun step uses dedicated worker.
    #[sqlx::test(fixtures("base", "dedicated_flows"))]
    #[serial]
    async fn test_dedicated_flow_mixed_lang_fallback(db: Pool<Postgres>) -> anyhow::Result<()> {
        initialize_tracing().await;
        let server = ApiServer::start(db.clone()).await?;
        let port = server.addr.port();

        let uuid = RunJob::from(JobPayload::Flow {
            path: "f/system/dedicated_mixed_lang_flow".to_string(),
            dedicated_worker: Some(true),
            apply_preprocessor: false,
            labels: None,
            version: 3000000000000012,
            job_token_scopes: None,
        })
        .arg("x", json!(5))
        .push(&db)
        .await;

        let listener = listen_for_completed_jobs(&db).await;
        in_test_worker_dedicated(
            db.clone(),
            listener.find(&uuid),
            port,
            vec![wp(
                "test-workspace",
                "flow/f/system/dedicated_mixed_lang_flow",
            )],
        )
        .await;

        let job = completed_job(uuid, &db).await;
        // bun: 5 + 10 = 15, bash: echo done = "done"
        assert_eq!(job.json_result().unwrap(), json!("done"));
        // The bun step ran on dedicated worker
        assert_ran_on_dedicated_worker(&db, uuid, "bun").await;
        Ok(())
    }

    /// Test a squashed for-loop with a bash step (unsupported for flow runners).
    /// The bash step can't spawn a flow runner, so each iteration falls back to normal execution.
    #[sqlx::test(fixtures("base", "dedicated_flows"))]
    #[serial]
    async fn test_dedicated_flow_runners_unsupported_lang(
        db: Pool<Postgres>,
    ) -> anyhow::Result<()> {
        initialize_tracing().await;
        // Reset dedicated_workers in WORKER_CONFIG to avoid pollution from previous tests.
        {
            let mut wc = (**windmill_common::worker::WORKER_CONFIG.load()).clone();
            wc.dedicated_worker = None;
            wc.dedicated_workers = None;
            wc.worker_tags = windmill_common::worker::DEFAULT_TAGS.clone();
            wc.priority_tags_sorted = vec![windmill_common::worker::PriorityTags {
                priority: 0,
                tags: wc.worker_tags.clone(),
            }];
            windmill_common::worker::store_suspended_pull_query(&wc).await;
            windmill_common::worker::store_pull_query(&wc).await;
            windmill_common::worker::WORKER_CONFIG.store(std::sync::Arc::new(wc));
        }
        let server = ApiServer::start(db.clone()).await?;
        let port = server.addr.port();

        let job = in_test_worker(
            db.clone(),
            async {
                RunJob::from(JobPayload::Flow {
                    path: "f/system/dedicated_flow_runners_bash".to_string(),
                    dedicated_worker: None,
                    apply_preprocessor: false,
                    labels: None,
                    version: 3000000000000013,
                    job_token_scopes: None,
                })
                .run_until_complete(&db, false, port)
                .await
            },
            port,
        )
        .await;

        // for-loop over [1, 2, 3], bash echo done = ["done", "done", "done"]
        assert_eq!(job.json_result().unwrap(), json!(["done", "done", "done"]));
        Ok(())
    }

    /// Test Python runner group: two Python scripts sharing a workspace dep annotation.
    #[cfg(feature = "python")]
    #[sqlx::test(fixtures("base", "dedicated_flows"))]
    #[serial]
    async fn test_dedicated_python_runner_group(db: Pool<Postgres>) -> anyhow::Result<()> {
        initialize_tracing().await;
        let server = ApiServer::start(db.clone()).await?;
        let port = server.addr.port();

        let uuid_a = RunJob::from(JobPayload::ScriptHash {
            hash: windmill_common::scripts::ScriptHash(300050),
            path: "f/system/py_rg_script_a".to_string(),
            cache_ttl: None,
            cache_ignore_s3_path: None,
            dedicated_worker: Some(true),
            language: windmill_common::scripts::ScriptLang::Python3,
            priority: None,
            apply_preprocessor: false,
            labels: None,
            concurrency_settings: windmill_common::runnable_settings::ConcurrencySettings::default(
            ),
            debouncing_settings: windmill_common::runnable_settings::DebouncingSettings::default(),
            job_token_scopes: None,
        })
        .arg("x", json!(5))
        .push(&db)
        .await;

        let uuid_b = RunJob::from(JobPayload::ScriptHash {
            hash: windmill_common::scripts::ScriptHash(300051),
            path: "f/system/py_rg_script_b".to_string(),
            cache_ttl: None,
            cache_ignore_s3_path: None,
            dedicated_worker: Some(true),
            language: windmill_common::scripts::ScriptLang::Python3,
            priority: None,
            apply_preprocessor: false,
            labels: None,
            concurrency_settings: windmill_common::runnable_settings::ConcurrencySettings::default(
            ),
            debouncing_settings: windmill_common::runnable_settings::DebouncingSettings::default(),
            job_token_scopes: None,
        })
        .arg("x", json!(5))
        .push(&db)
        .await;

        let listener = listen_for_completed_jobs(&db).await;
        in_test_worker_dedicated(
            db.clone(),
            async {
                wait_for_all(listener, &[uuid_a, uuid_b]).await;
            },
            port,
            vec![
                wp("test-workspace", "f/system/py_rg_script_a"),
                wp("test-workspace", "f/system/py_rg_script_b"),
            ],
        )
        .await;

        let job_a = completed_job(uuid_a, &db).await;
        let job_b = completed_job(uuid_b, &db).await;
        // helper(5) = 50, + 100
        assert_eq!(job_a.json_result().unwrap(), json!(150));
        assert_eq!(job_b.json_result().unwrap(), json!(205));
        assert_ran_on_dedicated_worker(&db, uuid_a, "python3").await;
        assert_ran_on_dedicated_worker(&db, uuid_b, "python3").await;
        Ok(())
    }

    /// Test preprocessor in a runner group. Script with preprocessor shares a workspace dep
    /// with another script, forming a runner group. Tests exec_preprocess:{path}:{args} protocol.
    #[sqlx::test(fixtures("base", "dedicated_flows"))]
    #[serial]
    async fn test_dedicated_runner_group_preprocessor(db: Pool<Postgres>) -> anyhow::Result<()> {
        initialize_tracing().await;
        let server = ApiServer::start(db.clone()).await?;
        let port = server.addr.port();

        // Run the preprocessor script with apply_preprocessor=true
        let uuid_pre = RunJob::from(JobPayload::ScriptHash {
            hash: windmill_common::scripts::ScriptHash(300052),
            path: "f/system/rg_preprocess_script".to_string(),
            cache_ttl: None,
            cache_ignore_s3_path: None,
            dedicated_worker: Some(true),
            language: windmill_common::scripts::ScriptLang::Bun,
            priority: None,
            apply_preprocessor: true,
            labels: None,
            concurrency_settings: windmill_common::runnable_settings::ConcurrencySettings::default(
            ),
            debouncing_settings: windmill_common::runnable_settings::DebouncingSettings::default(),
            job_token_scopes: None,
        })
        .arg("x", json!(5))
        .push(&db)
        .await;

        // Also run the other script in the group (no preprocessor)
        let uuid_other = RunJob::from(JobPayload::ScriptHash {
            hash: windmill_common::scripts::ScriptHash(300053),
            path: "f/system/rg_preprocess_other".to_string(),
            cache_ttl: None,
            cache_ignore_s3_path: None,
            dedicated_worker: Some(true),
            language: windmill_common::scripts::ScriptLang::Bun,
            priority: None,
            apply_preprocessor: false,
            labels: None,
            concurrency_settings: windmill_common::runnable_settings::ConcurrencySettings::default(
            ),
            debouncing_settings: windmill_common::runnable_settings::DebouncingSettings::default(),
            job_token_scopes: None,
        })
        .arg("x", json!(5))
        .push(&db)
        .await;

        let listener = listen_for_completed_jobs(&db).await;
        in_test_worker_dedicated(
            db.clone(),
            async {
                wait_for_all(listener, &[uuid_pre, uuid_other]).await;
            },
            port,
            vec![
                wp("test-workspace", "f/system/rg_preprocess_script"),
                wp("test-workspace", "f/system/rg_preprocess_other"),
            ],
        )
        .await;

        let job_pre = completed_job(uuid_pre, &db).await;
        let job_other = completed_job(uuid_other, &db).await;
        // preprocessor(5) → {x: 10}, main(10) → 110
        assert_eq!(job_pre.json_result().unwrap(), json!(110));
        // main(5) → 305
        assert_eq!(job_other.json_result().unwrap(), json!(305));
        assert_ran_on_dedicated_worker(&db, uuid_pre, "bun").await;
        assert_ran_on_dedicated_worker(&db, uuid_other, "bun").await;

        // Verify preprocessed flag was set on the preprocessor job
        let preprocessed: Option<bool> =
            sqlx::query_scalar("SELECT preprocessed FROM v2_job WHERE id = $1")
                .bind(uuid_pre)
                .fetch_one(&db)
                .await
                .unwrap();
        assert_eq!(preprocessed, Some(true));

        Ok(())
    }

    /// Test a dedicated flow with a BranchOne module.
    /// When x > 10, branch path (x + 100) is taken; otherwise default (x + 200).
    /// Tests that dedicated workers are spawned for modules inside branches.
    #[sqlx::test(fixtures("base", "dedicated_flows"))]
    #[serial]
    async fn test_dedicated_flow_branchone(db: Pool<Postgres>) -> anyhow::Result<()> {
        initialize_tracing().await;
        let server = ApiServer::start(db.clone()).await?;
        let port = server.addr.port();

        // Test with x=20 (branch taken: x + 100 = 120)
        let uuid_branch = RunJob::from(JobPayload::Flow {
            path: "f/system/dedicated_branch_flow".to_string(),
            dedicated_worker: Some(true),
            apply_preprocessor: false,
            labels: None,
            version: 3000000000000014,
            job_token_scopes: None,
        })
        .arg("x", json!(20))
        .push(&db)
        .await;

        // Test with x=5 (default taken: x + 200 = 205)
        let uuid_default = RunJob::from(JobPayload::Flow {
            path: "f/system/dedicated_branch_flow".to_string(),
            dedicated_worker: Some(true),
            apply_preprocessor: false,
            labels: None,
            version: 3000000000000014,
            job_token_scopes: None,
        })
        .arg("x", json!(5))
        .push(&db)
        .await;

        let listener = listen_for_completed_jobs(&db).await;
        in_test_worker_dedicated(
            db.clone(),
            async {
                wait_for_all(listener, &[uuid_branch, uuid_default]).await;
            },
            port,
            vec![wp("test-workspace", "flow/f/system/dedicated_branch_flow")],
        )
        .await;

        let job_branch = completed_job(uuid_branch, &db).await;
        let job_default = completed_job(uuid_default, &db).await;
        assert_eq!(job_branch.json_result().unwrap(), json!(120));
        assert_eq!(job_default.json_result().unwrap(), json!(205));
        assert_ran_on_dedicated_worker(&db, uuid_branch, "bun").await;
        assert_ran_on_dedicated_worker(&db, uuid_default, "bun").await;
        Ok(())
    }

    /// Test Python standalone preprocessor (execd_preprocess: protocol).
    /// preprocessor doubles x, main adds 100: preprocessor(5) → {x:10}, main(10) → 110.
    #[cfg(feature = "python")]
    #[sqlx::test(fixtures("base", "dedicated_flows"))]
    #[serial]
    async fn test_dedicated_python_preprocessor(db: Pool<Postgres>) -> anyhow::Result<()> {
        initialize_tracing().await;
        let server = ApiServer::start(db.clone()).await?;
        let port = server.addr.port();

        let uuid = RunJob::from(JobPayload::ScriptHash {
            hash: windmill_common::scripts::ScriptHash(300054),
            path: "f/system/py_preprocess_script".to_string(),
            cache_ttl: None,
            cache_ignore_s3_path: None,
            dedicated_worker: Some(true),
            language: windmill_common::scripts::ScriptLang::Python3,
            priority: None,
            apply_preprocessor: true,
            labels: None,
            concurrency_settings: windmill_common::runnable_settings::ConcurrencySettings::default(
            ),
            debouncing_settings: windmill_common::runnable_settings::DebouncingSettings::default(),
            job_token_scopes: None,
        })
        .arg("x", json!(5))
        .push(&db)
        .await;

        let listener = listen_for_completed_jobs(&db).await;
        in_test_worker_dedicated(
            db.clone(),
            listener.find(&uuid),
            port,
            vec![wp("test-workspace", "f/system/py_preprocess_script")],
        )
        .await;

        let job = completed_job(uuid, &db).await;
        assert_eq!(job.json_result().unwrap(), json!(110));
        assert_ran_on_dedicated_worker(&db, uuid, "python").await;

        let preprocessed: Option<bool> =
            sqlx::query_scalar("SELECT preprocessed FROM v2_job WHERE id = $1")
                .bind(uuid)
                .fetch_one(&db)
                .await
                .unwrap();
        assert_eq!(preprocessed, Some(true));
        Ok(())
    }

    /// Test Deno standalone preprocessor (execd_preprocess: protocol).
    /// preprocessor doubles x, main adds 100: preprocessor(5) → {x:10}, main(10) → 110.
    #[sqlx::test(fixtures("base", "dedicated_flows"))]
    #[serial]
    async fn test_dedicated_deno_preprocessor(db: Pool<Postgres>) -> anyhow::Result<()> {
        initialize_tracing().await;
        let server = ApiServer::start(db.clone()).await?;
        let port = server.addr.port();

        let uuid = RunJob::from(JobPayload::ScriptHash {
            hash: windmill_common::scripts::ScriptHash(300055),
            path: "f/system/deno_preprocess_script".to_string(),
            cache_ttl: None,
            cache_ignore_s3_path: None,
            dedicated_worker: Some(true),
            language: windmill_common::scripts::ScriptLang::Deno,
            priority: None,
            apply_preprocessor: true,
            labels: None,
            concurrency_settings: windmill_common::runnable_settings::ConcurrencySettings::default(
            ),
            debouncing_settings: windmill_common::runnable_settings::DebouncingSettings::default(),
            job_token_scopes: None,
        })
        .arg("x", json!(5))
        .push(&db)
        .await;

        let listener = listen_for_completed_jobs(&db).await;
        in_test_worker_dedicated(
            db.clone(),
            listener.find(&uuid),
            port,
            vec![wp("test-workspace", "f/system/deno_preprocess_script")],
        )
        .await;

        let job = completed_job(uuid, &db).await;
        assert_eq!(job.json_result().unwrap(), json!(110));
        assert_ran_on_dedicated_worker(&db, uuid, "deno").await;

        let preprocessed: Option<bool> =
            sqlx::query_scalar("SELECT preprocessed FROM v2_job WHERE id = $1")
                .bind(uuid)
                .fetch_one(&db)
                .await
                .unwrap();
        assert_eq!(preprocessed, Some(true));
        Ok(())
    }

    /// Test Bunnative standalone preprocessor (V8 isolate path).
    /// preprocessor doubles x, main adds 100: preprocessor(5) → {x:10}, main(10) → 110.
    #[cfg(feature = "deno_core")]
    #[sqlx::test(fixtures("base", "dedicated_flows"))]
    #[serial]
    async fn test_dedicated_bunnative_preprocessor(db: Pool<Postgres>) -> anyhow::Result<()> {
        initialize_tracing().await;
        let server = ApiServer::start(db.clone()).await?;
        let port = server.addr.port();

        let uuid = RunJob::from(JobPayload::ScriptHash {
            hash: windmill_common::scripts::ScriptHash(300058),
            path: "f/system/bunnative_preprocess_script".to_string(),
            cache_ttl: None,
            cache_ignore_s3_path: None,
            dedicated_worker: Some(true),
            language: windmill_common::scripts::ScriptLang::Bunnative,
            priority: None,
            apply_preprocessor: true,
            labels: None,
            concurrency_settings: windmill_common::runnable_settings::ConcurrencySettings::default(
            ),
            debouncing_settings: windmill_common::runnable_settings::DebouncingSettings::default(),
            job_token_scopes: None,
        })
        .arg("x", json!(5))
        .push(&db)
        .await;

        let listener = listen_for_completed_jobs(&db).await;
        in_test_worker_dedicated(
            db.clone(),
            listener.find(&uuid),
            port,
            vec![wp("test-workspace", "f/system/bunnative_preprocess_script")],
        )
        .await;

        let job = completed_job(uuid, &db).await;
        assert_eq!(job.json_result().unwrap(), json!(110));
        assert_ran_on_dedicated_worker(&db, uuid, "nativets").await;

        let preprocessed: Option<bool> =
            sqlx::query_scalar("SELECT preprocessed FROM v2_job WHERE id = $1")
                .bind(uuid)
                .fetch_one(&db)
                .await
                .unwrap();
        assert_eq!(preprocessed, Some(true));
        Ok(())
    }

    /// Test Python runner group preprocessor (exec_preprocess:{path}:{args} protocol).
    /// Two Python scripts sharing a workspace dep, one has a preprocessor.
    #[cfg(feature = "python")]
    #[sqlx::test(fixtures("base", "dedicated_flows"))]
    #[serial]
    async fn test_dedicated_python_runner_group_preprocessor(
        db: Pool<Postgres>,
    ) -> anyhow::Result<()> {
        initialize_tracing().await;
        let server = ApiServer::start(db.clone()).await?;
        let port = server.addr.port();

        let uuid_pre = RunJob::from(JobPayload::ScriptHash {
            hash: windmill_common::scripts::ScriptHash(300056),
            path: "f/system/py_rg_preprocess_a".to_string(),
            cache_ttl: None,
            cache_ignore_s3_path: None,
            dedicated_worker: Some(true),
            language: windmill_common::scripts::ScriptLang::Python3,
            priority: None,
            apply_preprocessor: true,
            labels: None,
            concurrency_settings: windmill_common::runnable_settings::ConcurrencySettings::default(
            ),
            debouncing_settings: windmill_common::runnable_settings::DebouncingSettings::default(),
            job_token_scopes: None,
        })
        .arg("x", json!(5))
        .push(&db)
        .await;

        let uuid_other = RunJob::from(JobPayload::ScriptHash {
            hash: windmill_common::scripts::ScriptHash(300057),
            path: "f/system/py_rg_preprocess_b".to_string(),
            cache_ttl: None,
            cache_ignore_s3_path: None,
            dedicated_worker: Some(true),
            language: windmill_common::scripts::ScriptLang::Python3,
            priority: None,
            apply_preprocessor: false,
            labels: None,
            concurrency_settings: windmill_common::runnable_settings::ConcurrencySettings::default(
            ),
            debouncing_settings: windmill_common::runnable_settings::DebouncingSettings::default(),
            job_token_scopes: None,
        })
        .arg("x", json!(5))
        .push(&db)
        .await;

        let listener = listen_for_completed_jobs(&db).await;
        in_test_worker_dedicated(
            db.clone(),
            async {
                wait_for_all(listener, &[uuid_pre, uuid_other]).await;
            },
            port,
            vec![
                wp("test-workspace", "f/system/py_rg_preprocess_a"),
                wp("test-workspace", "f/system/py_rg_preprocess_b"),
            ],
        )
        .await;

        let job_pre = completed_job(uuid_pre, &db).await;
        let job_other = completed_job(uuid_other, &db).await;
        // preprocessor(5) → {x: 10}, main(10) → 110
        assert_eq!(job_pre.json_result().unwrap(), json!(110));
        // main(5) → 305
        assert_eq!(job_other.json_result().unwrap(), json!(305));
        assert_ran_on_dedicated_worker(&db, uuid_pre, "python3").await;
        assert_ran_on_dedicated_worker(&db, uuid_other, "python3").await;

        let preprocessed: Option<bool> =
            sqlx::query_scalar("SELECT preprocessed FROM v2_job WHERE id = $1")
                .bind(uuid_pre)
                .fetch_one(&db)
                .await
                .unwrap();
        assert_eq!(preprocessed, Some(true));
        Ok(())
    }

    /// Test that two workspaces with the same script path are correctly isolated.
    /// Workspace 1: dedicated_double returns x * 2, Workspace 2: returns x * 3.
    #[sqlx::test(fixtures("base", "dedicated_flows"))]
    #[serial]
    async fn test_dedicated_cross_workspace_isolation(db: Pool<Postgres>) -> anyhow::Result<()> {
        initialize_tracing().await;
        let server = ApiServer::start(db.clone()).await?;
        let port = server.addr.port();

        let uuid_ws1 = RunJob::from(JobPayload::ScriptHash {
            hash: windmill_common::scripts::ScriptHash(300001),
            path: "f/system/dedicated_double".to_string(),
            cache_ttl: None,
            cache_ignore_s3_path: None,
            dedicated_worker: Some(true),
            language: windmill_common::scripts::ScriptLang::Bun,
            priority: None,
            apply_preprocessor: false,
            labels: None,
            concurrency_settings: windmill_common::runnable_settings::ConcurrencySettings::default(
            ),
            debouncing_settings: windmill_common::runnable_settings::DebouncingSettings::default(),
            job_token_scopes: None,
        })
        .arg("x", json!(7))
        .push(&db)
        .await;

        let uuid_ws2 = RunJob::from(JobPayload::ScriptHash {
            hash: windmill_common::scripts::ScriptHash(300040),
            path: "f/system/dedicated_double".to_string(),
            cache_ttl: None,
            cache_ignore_s3_path: None,
            dedicated_worker: Some(true),
            language: windmill_common::scripts::ScriptLang::Bun,
            priority: None,
            apply_preprocessor: false,
            labels: None,
            concurrency_settings: windmill_common::runnable_settings::ConcurrencySettings::default(
            ),
            debouncing_settings: windmill_common::runnable_settings::DebouncingSettings::default(),
            job_token_scopes: None,
        })
        .workspace("test-workspace-2")
        .arg("x", json!(7))
        .push(&db)
        .await;

        let listener = listen_for_completed_jobs(&db).await;
        in_test_worker_dedicated(
            db.clone(),
            async {
                wait_for_all(listener, &[uuid_ws1, uuid_ws2]).await;
            },
            port,
            vec![
                wp("test-workspace", "f/system/dedicated_double"),
                wp("test-workspace-2", "f/system/dedicated_double"),
            ],
        )
        .await;

        let job_ws1 = completed_job(uuid_ws1, &db).await;
        let job_ws2 = completed_job(uuid_ws2, &db).await;
        // Workspace 1: x * 2 = 14, Workspace 2: x * 3 = 21
        assert_eq!(job_ws1.json_result().unwrap(), json!(14));
        assert_eq!(job_ws2.json_result().unwrap(), json!(21));
        assert_ran_on_dedicated_worker(&db, uuid_ws1, "bun").await;
        assert_ran_on_dedicated_worker(&db, uuid_ws2, "bun").await;
        Ok(())
    }

    /// Test a dedicated worker script that uses a relative import to another workspace script.
    /// Verifies that build_loader's CURRENT_PATH resolves imports correctly.
    #[sqlx::test(fixtures("base", "dedicated_flows"))]
    #[serial]
    async fn test_dedicated_bun_relative_import(db: Pool<Postgres>) -> anyhow::Result<()> {
        initialize_tracing().await;
        let server = ApiServer::start(db.clone()).await?;
        let port = server.addr.port();

        let uuid = RunJob::from(JobPayload::ScriptHash {
            hash: windmill_common::scripts::ScriptHash(300061),
            path: "f/system/dedicated_with_import".to_string(),
            cache_ttl: None,
            cache_ignore_s3_path: None,
            dedicated_worker: Some(true),
            language: windmill_common::scripts::ScriptLang::Bun,
            priority: None,
            apply_preprocessor: false,
            labels: None,
            concurrency_settings: windmill_common::runnable_settings::ConcurrencySettings::default(
            ),
            debouncing_settings: windmill_common::runnable_settings::DebouncingSettings::default(),
            job_token_scopes: None,
        })
        .arg("x", json!(5))
        .push(&db)
        .await;

        let listener = listen_for_completed_jobs(&db).await;
        in_test_worker_dedicated(
            db.clone(),
            listener.find(&uuid),
            port,
            vec![wp("test-workspace", "f/system/dedicated_with_import")],
        )
        .await;

        let job = completed_job(uuid, &db).await;
        // helper(5) = 50, main = 50 + 1 = 51
        assert_eq!(job.json_result().unwrap(), json!(51));
        assert_ran_on_dedicated_worker(&db, uuid, "bun").await;
        Ok(())
    }

    /// Code outside of main runs with the process's workspace admin token; each job still runs
    /// main with its caller's.
    #[sqlx::test(fixtures("base", "dedicated_flows"))]
    #[serial]
    async fn test_dedicated_module_level_call(db: Pool<Postgres>) -> anyhow::Result<()> {
        initialize_tracing().await;
        let server = ApiServer::start(db.clone()).await?;
        let port = server.addr.port();
        let code = r#"
const get = () => fetch(
    `${process.env.BASE_URL}/api/w/test-workspace/variables/get_value/u/test-user/private`,
    { headers: { Authorization: "Bearer " + process.env.WM_TOKEN } },
);
const atStart = await (await get()).json();
export async function main() {
    return [atStart, (await get()).ok, process.env.WM_EMAIL];
}"#;
        insert_dedicated_script(&db, 300913, "bun", code).await;
        sqlx::query(
            "INSERT INTO variable(workspace_id, path, value, is_secret)
             VALUES ('test-workspace', 'u/test-user/private', 'of-test-user', false)",
        )
        .execute(&db)
        .await?;
        let path = "f/system/identity_bun";
        let uuid = RunJob::from(JobPayload::ScriptHash {
            hash: windmill_common::scripts::ScriptHash(300913),
            path: path.to_string(),
            cache_ttl: None,
            cache_ignore_s3_path: None,
            dedicated_worker: Some(true),
            language: windmill_common::scripts::ScriptLang::Bun,
            priority: None,
            apply_preprocessor: false,
            labels: None,
            concurrency_settings: Default::default(),
            debouncing_settings: Default::default(),
            job_token_scopes: None,
        })
        .as_user("test-user-2", "test2@windmill.dev")
        .push(&db)
        .await;
        let listener = listen_for_completed_jobs(&db).await;
        in_test_worker_dedicated(
            db.clone(),
            listener.find(&uuid),
            port,
            vec![wp("test-workspace", path)],
        )
        .await;
        let job = completed_job(uuid, &db).await;
        assert_eq!(
            job.json_result().unwrap(),
            json!(["of-test-user", false, "test2@windmill.dev"])
        );
        assert_ran_on_dedicated_worker(&db, uuid, "bun").await;
        Ok(())
    }

    /// A process that exits before it is ready fails the jobs handed to it with its output, and
    /// the worker keeps running rather than restarting into the same failure.
    #[sqlx::test(fixtures("base", "dedicated_flows"))]
    #[serial]
    async fn test_dedicated_process_exits_before_ready(db: Pool<Postgres>) -> anyhow::Result<()> {
        initialize_tracing().await;
        let server = ApiServer::start(db.clone()).await?;
        let port = server.addr.port();
        let code = r#"
console.error("cannot start here, token:", process.env.WM_TOKEN);
process.exit(1);
export async function main() { return 1; }"#;
        insert_dedicated_script(&db, 300914, "bun", code).await;
        let path = "f/system/identity_bun";
        let uuid = RunJob::from(JobPayload::ScriptHash {
            hash: windmill_common::scripts::ScriptHash(300914),
            path: path.to_string(),
            cache_ttl: None,
            cache_ignore_s3_path: None,
            dedicated_worker: Some(true),
            language: windmill_common::scripts::ScriptLang::Bun,
            priority: None,
            apply_preprocessor: false,
            labels: None,
            concurrency_settings: Default::default(),
            debouncing_settings: Default::default(),
            job_token_scopes: None,
        })
        .push(&db)
        .await;
        let listener = listen_for_completed_jobs(&db).await;
        tokio::time::timeout(
            std::time::Duration::from_secs(60),
            in_test_worker_dedicated(
                db.clone(),
                listener.find(&uuid),
                port,
                vec![wp("test-workspace", path)],
            ),
        )
        .await?;
        let job = completed_job(uuid, &db).await;
        assert!(!job.success);
        let result = job.json_result().unwrap().to_string();
        assert!(result.contains("exited before it was ready"), "{result}");
        // The token it starts with is an admin's, and every job failed this way gets the output.
        assert!(result.contains("cannot start here, token: ***"), "{result}");
        Ok(())
    }

    /// A process that exits while running a job fails that job only: the jobs after it wait for
    /// the process to be started again.
    #[sqlx::test(fixtures("base", "dedicated_flows"))]
    #[serial]
    async fn test_dedicated_process_exits_after_ready(db: Pool<Postgres>) -> anyhow::Result<()> {
        initialize_tracing().await;
        let server = ApiServer::start(db.clone()).await?;
        let port = server.addr.port();
        let code = r#"
export async function main(crash: boolean) {
    if (crash) process.exit(3);
    return 42;
}"#;
        insert_dedicated_script(&db, 300915, "bun", code).await;
        let path = "f/system/identity_bun";
        let run = |crash: bool| {
            RunJob::from(JobPayload::ScriptHash {
                hash: windmill_common::scripts::ScriptHash(300915),
                path: path.to_string(),
                cache_ttl: None,
                cache_ignore_s3_path: None,
                dedicated_worker: Some(true),
                language: windmill_common::scripts::ScriptLang::Bun,
                priority: None,
                apply_preprocessor: false,
                labels: None,
                concurrency_settings: Default::default(),
                debouncing_settings: Default::default(),
                job_token_scopes: None,
            })
            .arg("crash", json!(crash))
        };
        let crashed = run(true).push(&db).await;
        let after = run(false).push(&db).await;
        let listener = listen_for_completed_jobs(&db).await;
        tokio::time::timeout(
            std::time::Duration::from_secs(60),
            in_test_worker_dedicated(
                db.clone(),
                listener.find(&after),
                port,
                vec![wp("test-workspace", path)],
            ),
        )
        .await?;
        let crashed = completed_job(crashed, &db).await;
        assert!(!crashed.success);
        let result = crashed.json_result().unwrap().to_string();
        assert!(result.contains("exited while running a job"), "{result}");
        let after = completed_job(after, &db).await;
        assert_eq!(after.json_result().unwrap(), json!(42));
        Ok(())
    }

    /// Test a dedicated Python worker script that uses a relative import.
    /// Verifies that the Python loader resolves relative imports correctly.
    #[cfg(feature = "python")]
    #[sqlx::test(fixtures("base", "dedicated_flows"))]
    #[serial]
    async fn test_dedicated_python_relative_import(db: Pool<Postgres>) -> anyhow::Result<()> {
        initialize_tracing().await;
        let server = ApiServer::start(db.clone()).await?;
        let port = server.addr.port();

        let uuid = RunJob::from(JobPayload::ScriptHash {
            hash: windmill_common::scripts::ScriptHash(300063),
            path: "f/system/py_dedicated_with_import".to_string(),
            cache_ttl: None,
            cache_ignore_s3_path: None,
            dedicated_worker: Some(true),
            language: windmill_common::scripts::ScriptLang::Python3,
            priority: None,
            apply_preprocessor: false,
            labels: None,
            concurrency_settings: windmill_common::runnable_settings::ConcurrencySettings::default(
            ),
            debouncing_settings: windmill_common::runnable_settings::DebouncingSettings::default(),
            job_token_scopes: None,
        })
        .arg("x", json!(5))
        .push(&db)
        .await;

        let listener = listen_for_completed_jobs(&db).await;
        in_test_worker_dedicated(
            db.clone(),
            listener.find(&uuid),
            port,
            vec![wp("test-workspace", "f/system/py_dedicated_with_import")],
        )
        .await;

        let job = completed_job(uuid, &db).await;
        // helper(5) = 50, main = 50 + 1 = 51
        assert_eq!(job.json_result().unwrap(), json!(51));
        assert_ran_on_dedicated_worker(&db, uuid, "python").await;
        Ok(())
    }

    /// Test a dedicated flow with a simple non-squashed for-loop (single step).
    /// is_simple_modules optimization inlines the step into the sub-flow job.
    /// The dedicated worker map uses node_id (parent loop id) as key.
    #[sqlx::test(fixtures("base", "dedicated_flows"))]
    #[serial]
    async fn test_dedicated_flow_forloop_simple(db: Pool<Postgres>) -> anyhow::Result<()> {
        initialize_tracing().await;
        let server = ApiServer::start(db.clone()).await?;
        let port = server.addr.port();

        let uuid = RunJob::from(JobPayload::Flow {
            path: "f/system/dedicated_forloop_flow".to_string(),
            dedicated_worker: Some(true),
            apply_preprocessor: false,
            labels: None,
            version: 3000000000000015,
            job_token_scopes: None,
        })
        .push(&db)
        .await;

        let listener = listen_for_completed_jobs(&db).await;
        in_test_worker_dedicated(
            db.clone(),
            listener.find(&uuid),
            port,
            vec![wp("test-workspace", "flow/f/system/dedicated_forloop_flow")],
        )
        .await;

        let job = completed_job(uuid, &db).await;
        // for-loop over [1, 2, 3], each * 10 = [10, 20, 30]
        assert_eq!(job.json_result().unwrap(), json!([10, 20, 30]));
        assert_ran_on_dedicated_worker(&db, uuid, "bun").await;
        Ok(())
    }

    /// Test a dedicated flow with a non-simple for-loop (multi-step).
    /// Two inner steps make is_simple_modules false, so each step runs as a
    /// separate job with runnable_path including /forloop-N/ nesting segments.
    /// Tests the extract_flow_root dispatch path.
    #[sqlx::test(fixtures("base", "dedicated_flows"))]
    #[serial]
    async fn test_dedicated_flow_forloop_multi_step(db: Pool<Postgres>) -> anyhow::Result<()> {
        initialize_tracing().await;
        let server = ApiServer::start(db.clone()).await?;
        let port = server.addr.port();

        let uuid = RunJob::from(JobPayload::Flow {
            path: "f/system/dedicated_forloop_multi_step_flow".to_string(),
            dedicated_worker: Some(true),
            apply_preprocessor: false,
            labels: None,
            version: 3000000000000019,
            job_token_scopes: None,
        })
        .push(&db)
        .await;

        let listener = listen_for_completed_jobs(&db).await;
        in_test_worker_dedicated(
            db.clone(),
            listener.find(&uuid),
            port,
            vec![wp(
                "test-workspace",
                "flow/f/system/dedicated_forloop_multi_step_flow",
            )],
        )
        .await;

        let job = completed_job(uuid, &db).await;
        // for-loop over [1, 2, 3]: step b = value+1, step c = b*10
        // iter 1: 1+1=2, 2*10=20; iter 2: 2+1=3, 3*10=30; iter 3: 3+1=4, 4*10=40
        assert_eq!(job.json_result().unwrap(), json!([20, 30, 40]));
        assert_ran_on_dedicated_worker(&db, uuid, "bun").await;
        Ok(())
    }

    /// Test a dedicated flow with a while-loop.
    /// Inner step (x + 1) runs until result >= 3, with early stop.
    #[sqlx::test(fixtures("base", "dedicated_flows"))]
    #[serial]
    async fn test_dedicated_flow_whileloop(db: Pool<Postgres>) -> anyhow::Result<()> {
        initialize_tracing().await;
        let server = ApiServer::start(db.clone()).await?;
        let port = server.addr.port();

        let uuid = RunJob::from(JobPayload::Flow {
            path: "f/system/dedicated_whileloop_flow".to_string(),
            dedicated_worker: Some(true),
            apply_preprocessor: false,
            labels: None,
            version: 3000000000000016,
            job_token_scopes: None,
        })
        .arg("x", json!(1))
        .push(&db)
        .await;

        let listener = listen_for_completed_jobs(&db).await;
        in_test_worker_dedicated(
            db.clone(),
            listener.find(&uuid),
            port,
            vec![wp(
                "test-workspace",
                "flow/f/system/dedicated_whileloop_flow",
            )],
        )
        .await;

        let job = completed_job(uuid, &db).await;
        // x=1: n=1→2 (continue), n=2→3 (stop). While-loop returns array of results.
        assert_eq!(job.json_result().unwrap(), json!([2, 3]));
        assert_ran_on_dedicated_worker(&db, uuid, "bun").await;
        Ok(())
    }

    /// Test a dedicated flow with BranchAll (parallel branches).
    /// Two branches: x+100 and x+200, both should dispatch to dedicated workers.
    #[sqlx::test(fixtures("base", "dedicated_flows"))]
    #[serial]
    async fn test_dedicated_flow_branchall(db: Pool<Postgres>) -> anyhow::Result<()> {
        initialize_tracing().await;
        let server = ApiServer::start(db.clone()).await?;
        let port = server.addr.port();

        let uuid = RunJob::from(JobPayload::Flow {
            path: "f/system/dedicated_branchall_flow".to_string(),
            dedicated_worker: Some(true),
            apply_preprocessor: false,
            labels: None,
            version: 3000000000000017,
            job_token_scopes: None,
        })
        .arg("x", json!(5))
        .push(&db)
        .await;

        let listener = listen_for_completed_jobs(&db).await;
        in_test_worker_dedicated(
            db.clone(),
            listener.find(&uuid),
            port,
            vec![wp(
                "test-workspace",
                "flow/f/system/dedicated_branchall_flow",
            )],
        )
        .await;

        let job = completed_job(uuid, &db).await;
        // BranchAll returns array of branch results: [105, 205]
        assert_eq!(job.json_result().unwrap(), json!([105, 205]));
        assert_ran_on_dedicated_worker(&db, uuid, "bun").await;
        Ok(())
    }

    /// Test a dedicated flow with deeply nested structure: for-loop containing a branchone.
    /// Tests dispatch through forloop-N/branchone-0/step_id path segments.
    #[sqlx::test(fixtures("base", "dedicated_flows"))]
    #[serial]
    async fn test_dedicated_flow_nested_branch_in_loop(db: Pool<Postgres>) -> anyhow::Result<()> {
        initialize_tracing().await;
        let server = ApiServer::start(db.clone()).await?;
        let port = server.addr.port();

        let uuid = RunJob::from(JobPayload::Flow {
            path: "f/system/dedicated_nested_flow".to_string(),
            dedicated_worker: Some(true),
            apply_preprocessor: false,
            labels: None,
            version: 3000000000000018,
            job_token_scopes: None,
        })
        .push(&db)
        .await;

        let listener = listen_for_completed_jobs(&db).await;
        in_test_worker_dedicated(
            db.clone(),
            listener.find(&uuid),
            port,
            vec![wp("test-workspace", "flow/f/system/dedicated_nested_flow")],
        )
        .await;

        let job = completed_job(uuid, &db).await;
        // for-loop [1, 2]:
        //   iter 1 (value=1): branchone condition 1>1 false → default: 1+200=201
        //   iter 2 (value=2): branchone condition 2>1 true → branch: 2+100=102
        assert_eq!(job.json_result().unwrap(), json!([201, 102]));
        assert_ran_on_dedicated_worker(&db, uuid, "bun").await;
        Ok(())
    }

    /// What a script of this shape returns: `[WM_EMAIL, whoami's email, whether it read the
    /// admin-only settings, x]`, the whoami sent with a token cached at import as SDK clients do.
    const IDENTITY_TS: &str = r#"
const cached = "Bearer " + process.env.WM_TOKEN;
let cachedInJob: string | undefined;
const get = (path: string, auth: string) =>
    fetch(`${process.env.BASE_URL ?? process.env.BASE_INTERNAL_URL}/api/w/test-workspace/${path}`, { headers: { Authorization: auth } });
export async function main(x: any) {
    cachedInJob ??= "Bearer " + process.env.WM_TOKEN;
    const who = await get("users/whoami", cached);
    const whoInJob = await get("users/whoami", cachedInJob);
    const settings = await get("workspaces/get_settings", "Bearer " + process.env.WM_TOKEN);
    const emails = new Set([(await who.json()).email, (await whoInJob.json()).email]);
    return [process.env.WM_EMAIL, [...emails].join(), settings.ok, x ?? null];
}"#;
    #[cfg(feature = "python")]
    const IDENTITY_PY: &str = r#"
import json, os, urllib.request, urllib.error
def get(path):
    req = urllib.request.Request(os.environ["BASE_INTERNAL_URL"] + "/api/w/test-workspace/" + path,
        headers={"Authorization": "Bearer " + os.environ["WM_TOKEN"]})
    try:
        return json.load(urllib.request.urlopen(req))
    except urllib.error.HTTPError:
        return None
def main(x = None):
    # The job of x = 1 cannot read this script; the next one, of x = 2, can.
    if x in (1, 2):
        from u.someone.helper import value
        assert x == 1 or value == 7
    return [os.environ["WM_EMAIL"], get("users/whoami")["email"], get("workspaces/get_settings") is not None, x]
"#;

    async fn insert_dedicated_script(db: &Pool<Postgres>, hash: i64, lang: &str, content: &str) {
        let lock = if lang == "python3" || lang == "deno" {
            ""
        } else {
            "{}\n//bun.lock\n<empty>"
        };
        sqlx::query(
            "INSERT INTO script(workspace_id, created_by, content, schema, summary, description,
                path, hash, language, lock, dedicated_worker)
             VALUES ('test-workspace', 'test-user', $1, '{}', '', '', $2, $3, $4::text::script_lang, $5, true)",
        )
        .bind(content)
        .bind(format!("f/system/identity_{lang}"))
        .bind(hash)
        .bind(lang)
        .bind(lock)
        .execute(db)
        .await
        .unwrap();
    }

    /// Jobs of different users share one process, each with its own token, for its variables,
    /// its API calls and the references in its arguments.
    async fn check_job_identity(
        db: Pool<Postgres>,
        lang: windmill_common::scripts::ScriptLang,
        mode: &str,
        content: &str,
    ) -> anyhow::Result<()> {
        initialize_tracing().await;
        let server = ApiServer::start(db.clone()).await?;
        let port = server.addr.port();
        let name = lang.as_str();
        insert_dedicated_script(&db, 300900, name, content).await;
        sqlx::query(
            "INSERT INTO variable(workspace_id, path, value, is_secret)
             VALUES ('test-workspace', 'u/test-user/private', 'of-test-user', false)",
        )
        .execute(&db)
        .await?;

        let admin = ("test-user", "test@windmill.dev");
        let other = ("test-user-2", "test2@windmill.dev");
        let path = format!("f/system/identity_{name}");
        let mut jobs = vec![];
        for (user, arg) in [
            (admin, json!("$var:u/test-user/private")),
            (other, json!("$var:u/test-user/private")),
            (other, json!(1)),
            (admin, json!(2)),
            (other, json!(3)),
        ] {
            jobs.push(
                RunJob::from(JobPayload::ScriptHash {
                    hash: windmill_common::scripts::ScriptHash(300900),
                    path: path.clone(),
                    cache_ttl: None,
                    cache_ignore_s3_path: None,
                    dedicated_worker: Some(true),
                    language: lang,
                    priority: None,
                    apply_preprocessor: false,
                    labels: None,
                    concurrency_settings: Default::default(),
                    debouncing_settings: Default::default(),
                    job_token_scopes: None,
                })
                .arg("x", arg)
                .as_user(user.0, user.1)
                .push(&db)
                .await,
            );
        }
        let listener = listen_for_completed_jobs(&db).await;
        in_test_worker_dedicated(
            db.clone(),
            wait_for_all(listener, &jobs),
            port,
            vec![wp("test-workspace", &path)],
        )
        .await;

        let (a, o) = (admin.1, other.1);
        let expected = [
            Some(json!([a, a, true, "of-test-user"])),
            // Its argument names a variable it cannot read: it alone fails.
            None,
            Some(json!([o, o, false, 1])),
            Some(json!([a, a, true, 2])),
            Some(json!([o, o, false, 3])),
        ];
        for (id, expected) in jobs.iter().zip(expected) {
            let job = completed_job(*id, &db).await;
            match expected {
                Some(expected) => assert_eq!(job.json_result().unwrap(), expected),
                None => assert!(!job.success),
            }
            assert_ran_on_dedicated_worker(&db, *id, mode).await;
        }
        let minted: i64 =
            sqlx::query_scalar("SELECT count(*) FROM token WHERE label NOT LIKE 'test token%'")
                .fetch_one(&db)
                .await?;
        assert_eq!(minted, 0);
        Ok(())
    }

    #[sqlx::test(fixtures("base"))]
    #[serial]
    async fn test_dedicated_job_identity_bun(db: Pool<Postgres>) -> anyhow::Result<()> {
        use windmill_common::scripts::ScriptLang;
        check_job_identity(db, ScriptLang::Bun, "bun", IDENTITY_TS).await
    }

    #[sqlx::test(fixtures("base"))]
    #[serial]
    async fn test_dedicated_job_identity_nodejs(db: Pool<Postgres>) -> anyhow::Result<()> {
        use windmill_common::scripts::ScriptLang;
        let content = format!("//nodejs\n{IDENTITY_TS}");
        check_job_identity(db, ScriptLang::Bun, "nodejs", &content).await
    }

    #[sqlx::test(fixtures("base"))]
    #[serial]
    async fn test_dedicated_job_identity_deno(db: Pool<Postgres>) -> anyhow::Result<()> {
        use windmill_common::scripts::ScriptLang;
        check_job_identity(db, ScriptLang::Deno, "deno", IDENTITY_TS).await
    }

    #[cfg(feature = "deno_core")]
    #[sqlx::test(fixtures("base"))]
    #[serial]
    async fn test_dedicated_job_identity_native(db: Pool<Postgres>) -> anyhow::Result<()> {
        use windmill_common::scripts::ScriptLang;
        let content = format!("//native\n{IDENTITY_TS}");
        check_job_identity(db, ScriptLang::Bunnative, "nativets", &content).await
    }

    #[cfg(feature = "python")]
    #[sqlx::test(fixtures("base"))]
    #[serial]
    async fn test_dedicated_job_identity_python(db: Pool<Postgres>) -> anyhow::Result<()> {
        use windmill_common::scripts::ScriptLang;
        sqlx::query(
            "INSERT INTO script(workspace_id, created_by, content, schema, summary, description,
                path, hash, language, lock)
             VALUES ('test-workspace', 'system', 'value = 7', '{}', '', '', 'u/someone/helper',
                300901, 'python3', '')",
        )
        .execute(&db)
        .await?;
        check_job_identity(db, ScriptLang::Python3, "python", IDENTITY_PY).await
    }

    /// A process that ends before completing its job fails it, instead of leaving it running.
    #[sqlx::test(fixtures("base", "dedicated_flows"))]
    #[serial]
    async fn test_flow_runner_exits_at_import(db: Pool<Postgres>) -> anyhow::Result<()> {
        initialize_tracing().await;
        let server = ApiServer::start(db.clone()).await?;
        let port = server.addr.port();
        // The job is handed over while the process is still importing the script.
        sqlx::query(
            "INSERT INTO flow_version(id, workspace_id, path, schema, value, created_by)
             SELECT 3000000000000099, workspace_id, path, schema, replace(value::text,
                'export function main', 'await new Promise((r) => setTimeout(r, 2000)); process.exit(1); export function main'
             )::jsonb, created_by FROM flow_version WHERE id = 3000000000000004",
        )
        .execute(&db)
        .await?;
        let run = RunJob::from(JobPayload::Flow {
            path: "f/system/dedicated_flow_runners".to_string(),
            dedicated_worker: None,
            apply_preprocessor: false,
            labels: None,
            version: 3000000000000099,
            job_token_scopes: None,
        });
        let job = tokio::time::timeout(
            std::time::Duration::from_secs(60),
            run.run_until_complete(&db, false, port),
        )
        .await?;
        assert!(job
            .json_result()
            .unwrap()
            .to_string()
            .contains("exited before completing"));
        assert!(!job.success);
        Ok(())
    }

    /// A flow the loop calls has step ids of its own: its jobs run its code, as its identity, and
    /// not the runner of the loop's step of that id.
    #[sqlx::test(fixtures("base"))]
    #[serial]
    async fn test_flow_runner_called_flow(db: Pool<Postgres>) -> anyhow::Result<()> {
        initialize_tracing().await;
        let server = ApiServer::start(db.clone()).await?;
        let port = server.addr.port();
        let step = |content: &str, inputs: serde_json::Value| {
            json!({ "id": "b", "value": {
                "type": "rawscript", "language": "bun", "content": content,
                "lock": "{}\n//bun.lock\n<empty>", "input_transforms": inputs,
            }})
        };
        let called = json!({ "modules": [step(
            "export function main() { return ['called', process.env.WM_EMAIL]; }", json!({}),
        )]});
        let outer = json!({ "modules": [{ "id": "a", "value": {
            "type": "forloopflow", "squash": true, "parallel": false, "skip_failures": false,
            "iterator": { "type": "javascript", "expr": "[1, 2]" },
            "modules": [
                { "id": "c", "value": {
                    "type": "flow", "path": "f/system/called", "input_transforms": {},
                }},
                step(
                    r#"
const base = `${process.env.BASE_URL}/api/w/test-workspace/users/whoami`;
const who = await fetch(base, { headers: { Authorization: "Bearer " + process.env.WM_TOKEN } });
const atImport = (await who.json()).email;
export function main(c: any) {
    const { WM_EMAIL, WM_FLOW_STEP_ID, WM_FLOW_PATH, WM_FLOW_JOB_ID } = process.env;
    return [c, atImport, WM_EMAIL, WM_FLOW_STEP_ID, !!WM_FLOW_PATH, !!WM_FLOW_JOB_ID];
}"#,
                    json!({ "c": { "type": "javascript", "expr": "results.c" } }),
                ),
            ],
        }}]});
        for (version, path, value, on_behalf_of) in [
            (
                3000000000000201i64,
                "f/system/called",
                &called,
                Some("u/test-user"),
            ),
            (3000000000000202, "f/system/outer", &outer, None),
        ] {
            sqlx::query(
                "INSERT INTO flow(workspace_id, summary, description, path, versions, schema,
                    value, edited_by, on_behalf_of, on_behalf_of_email)
                 VALUES ('test-workspace', '', '', $1, ARRAY[$2], '{}', $3, 'system', $4,
                    CASE WHEN $4 IS NOT NULL THEN 'test@windmill.dev' END)",
            )
            .bind(path)
            .bind(version)
            .bind(value)
            .bind(on_behalf_of)
            .execute(&db)
            .await?;
            sqlx::query(
                "INSERT INTO flow_version(id, workspace_id, path, schema, value, created_by)
                 VALUES ($1, 'test-workspace', $2, '{}', $3, 'system')",
            )
            .bind(version)
            .bind(path)
            .bind(value)
            .execute(&db)
            .await?;
        }
        let job = RunJob::from(JobPayload::Flow {
            path: "f/system/outer".to_string(),
            dedicated_worker: None,
            apply_preprocessor: false,
            labels: None,
            version: 3000000000000202,
            job_token_scopes: None,
        })
        .as_user("test-user-2", "test2@windmill.dev")
        .run_until_complete(&db, false, port)
        .await;
        let (called, caller) = (json!(["called", "test@windmill.dev"]), "test2@windmill.dev");
        let iteration = json!([called, caller, caller, "b", true, true]);
        assert_eq!(job.json_result().unwrap(), json!([iteration, iteration]));
        assert_ran_on_dedicated_worker(&db, job.id, "bun").await;
        Ok(())
    }

    /// A step that runs as someone else, asks for a sandbox or is a hub script is not run by a
    /// loop's runners, whose directories are removed with them.
    #[sqlx::test(fixtures("base"))]
    #[serial]
    async fn test_flow_runner_excluded_steps(db: Pool<Postgres>) -> anyhow::Result<()> {
        initialize_tracing().await;
        let server = ApiServer::start(db.clone()).await?;
        let port = server.addr.port();
        let content = "export function main() { return [process.env.WM_EMAIL, process.cwd()]; }";
        let sandboxed = format!("//sandbox\n{content}");
        for (hash, name, content, on_behalf_of) in [
            (300901i64, "plain", content, None),
            (300902, "as_other", content, Some("u/test-user")),
            (300903, "sandboxed", &sandboxed, None),
        ] {
            sqlx::query(
                "INSERT INTO script(workspace_id, created_by, content, schema, summary, description,
                    path, hash, language, lock, on_behalf_of, on_behalf_of_email)
                 VALUES ('test-workspace', 'test-user', $1, '{}', '', '', $2, $3, 'bun', $4, $5,
                    CASE WHEN $5 IS NOT NULL THEN 'test@windmill.dev' END)",
            )
            .bind(content)
            .bind(format!("f/system/{name}"))
            .bind(hash)
            .bind("{}\n//bun.lock\n<empty>")
            .bind(on_behalf_of)
            .execute(&db)
            .await?;
        }
        let step = |name: &str| {
            json!({ "id": name, "value": {
                "type": "script", "path": format!("f/system/{name}"), "input_transforms": {},
            }})
        };
        // A sandboxed job fails on a host without nsjail, so the hub step never runs there.
        let value = json!({ "modules": [{ "id": "a", "value": {
            "type": "forloopflow", "squash": true, "parallel": false, "skip_failures": false,
            "iterator": { "type": "javascript", "expr": "[1]" },
            "modules": [step("plain"), step("as_other"), step("sandboxed"),
                { "id": "hub", "value": { "type": "script", "path": "hub/1/none/none", "input_transforms": {} } }],
        }}]});
        sqlx::query(
            "INSERT INTO flow(workspace_id, summary, description, path, versions, schema, value, edited_by)
             VALUES ('test-workspace', '', '', 'f/system/excluded', ARRAY[3000000000000301], '{}', $1, 'system')",
        )
        .bind(&value)
        .execute(&db)
        .await?;
        sqlx::query(
            "INSERT INTO flow_version(id, workspace_id, path, schema, value, created_by)
             VALUES (3000000000000301, 'test-workspace', 'f/system/excluded', '{}', $1, 'system')",
        )
        .bind(&value)
        .execute(&db)
        .await?;
        RunJob::from(JobPayload::Flow {
            path: "f/system/excluded".to_string(),
            dedicated_worker: None,
            apply_preprocessor: false,
            labels: None,
            version: 3000000000000301,
            job_token_scopes: None,
        })
        .as_user("test-user-2", "test2@windmill.dev")
        .run_until_complete(&db, false, port)
        .await;
        let steps: Vec<(String, bool, Option<serde_json::Value>)> = sqlx::query_as(
            "SELECT j.flow_step_id, COALESCE(l.logs, '') LIKE '%dedicated worker bun:%', c.result
             FROM v2_job j JOIN v2_job_completed c USING (id) LEFT JOIN job_logs l ON l.job_id = j.id
             WHERE j.kind = 'script' ORDER BY j.created_at",
        )
        .fetch_all(&db)
        .await?;
        assert_eq!(steps.len(), 3, "{steps:?}");
        let ran = |i: usize| {
            let (step, on_runner, result) = &steps[i];
            (
                step.as_str(),
                *on_runner,
                result.as_ref().unwrap()[0].as_str().unwrap().to_string(),
            )
        };
        assert_eq!(ran(0), ("plain", true, "test2@windmill.dev".to_string()));
        assert_eq!(ran(1), ("as_other", false, "test@windmill.dev".to_string()));
        assert_eq!(
            (steps[2].0.as_str(), steps[2].1),
            ("sandboxed", false),
            "{steps:?}"
        );

        let runner_dir = steps[0].2.as_ref().unwrap()[1]
            .as_str()
            .unwrap()
            .to_string();
        assert!(runner_dir.contains("dedicated-"), "{runner_dir}");
        for _ in 0..100 {
            if !std::path::Path::new(&runner_dir).exists() {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(100)).await;
        }
        assert!(
            !std::path::Path::new(&runner_dir).exists(),
            "{runner_dir} was left"
        );
        Ok(())
    }
}
