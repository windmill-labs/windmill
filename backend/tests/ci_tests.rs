#[cfg(all(feature = "python", feature = "private"))]
mod ci_tests {
    use std::collections::HashMap;

    use sqlx::{Pool, Postgres};
    use tokio_stream::StreamExt;

    use windmill_api_client::types::{NewScript, ScriptLang};
    use windmill_test_utils::{in_test_worker, init_client, listen_for_completed_jobs};

    fn quick_ns(content: &str, path: &str, parent_hash: Option<String>) -> NewScript {
        NewScript {
            draft_only: None,
            content: content.into(),
            language: ScriptLang::Python3,
            lock: None,
            parent_hash,
            path: path.into(),
            concurrent_limit: None,
            concurrency_time_window_s: None,
            cache_ttl: None,
            dedicated_worker: None,
            description: "".to_string(),
            envs: vec![],
            is_template: None,
            kind: None,
            summary: "".to_string(),
            tag: None,
            schema: HashMap::new(),
            ws_error_handler_muted: Some(false),
            priority: None,
            delete_after_secs: None,
            timeout: None,
            restart_unless_cancelled: None,
            deployment_message: None,
            concurrency_key: None,
            visible_to_runner_only: None,
            auto_kind: None,
            codebase: None,
            has_preprocessor: None,
            on_behalf_of_email: None,
            assets: vec![],
            modules: None,
        }
    }

    /// The tests panel of a script: each test with why it would not run, if it would not.
    async fn ci_test_panel(
        port: u16,
        w: &str,
        path: &str,
    ) -> anyhow::Result<Vec<(String, Option<String>)>> {
        let panel = reqwest::Client::new()
            .get(format!(
                "http://localhost:{port}/api/w/{w}/scripts/ci_test_results/script/{path}"
            ))
            .bearer_auth("SECRET_TOKEN")
            .send()
            .await?
            .error_for_status()?
            .json::<Vec<serde_json::Value>>()
            .await?;
        Ok(panel
            .iter()
            .map(|r| {
                (
                    r["test_script_path"]
                        .as_str()
                        .unwrap_or_default()
                        .to_string(),
                    r["skipped_reason"].as_str().map(str::to_string),
                )
            })
            .collect())
    }

    /// Test 2: Deploying a script automatically triggers CI test jobs for test scripts
    /// that reference it via the `# test:` annotation.
    #[sqlx::test(fixtures("base"))]
    async fn test_ci_test_trigger_on_deploy(db: Pool<Postgres>) -> anyhow::Result<()> {
        let (client, port, _s) = init_client(db.clone()).await;

        // Step 1: Create the test script with a CI annotation targeting deploy_target.
        // This inserts a ci_test_reference row.
        client
            .create_script(
                "test-workspace",
                &quick_ns(
                    "# test: script/u/test-user/deploy_target\ndef main():\n    return True",
                    "u/test-user/ci_test_for_deploy",
                    None,
                ),
            )
            .await
            .unwrap();

        // Process the test script's dependency (lock generation) job
        let mut completed = listen_for_completed_jobs(&db).await;
        in_test_worker(&db, completed.next(), port).await;

        // Step 2: Create the target script. Its dependency job, once processed,
        // will call trigger_ci_tests_for_item which finds our test script.
        client
            .create_script(
                "test-workspace",
                &quick_ns(
                    "def main():\n    return 42",
                    "u/test-user/deploy_target",
                    None,
                ),
            )
            .await
            .unwrap();

        // Process the target script's dependency job → CI trigger fires in tokio::spawn
        let mut completed = listen_for_completed_jobs(&db).await;
        in_test_worker(&db, completed.next(), port).await;

        // Give the spawned trigger task time to push the CI test job
        tokio::time::sleep(std::time::Duration::from_secs(1)).await;

        // Verify a CI test job was queued
        let ci_jobs = sqlx::query!(
            "SELECT j.id, j.runnable_path, j.trigger_kind::text as trigger_kind \
             FROM v2_job j \
             WHERE j.workspace_id = 'test-workspace' \
               AND j.trigger_kind = 'ci_test'"
        )
        .fetch_all(&db)
        .await?;

        assert_eq!(ci_jobs.len(), 1, "expected exactly 1 CI test job");
        assert_eq!(
            ci_jobs[0].runnable_path.as_deref(),
            Some("u/test-user/ci_test_for_deploy"),
            "CI test job should run the test script"
        );
        assert_eq!(
            ci_jobs[0].trigger_kind.as_deref(),
            Some("ci_test"),
            "trigger_kind should be ci_test"
        );

        Ok(())
    }

    /// A CI test runs as its own script's identity, whoever deploys the tested item, and only
    /// for items that identity can write: naming another item is refused at deploy, and a
    /// stored reference to one is skipped when the item is deployed.
    #[sqlx::test(fixtures("base"))]
    async fn test_ci_test_runs_as_its_author(db: Pool<Postgres>) -> anyhow::Result<()> {
        const W: &str = "test-workspace";
        let (_client, port, _s) = init_client(db.clone()).await;
        let http = reqwest::Client::new();
        let deploy = |token: &'static str, content: &'static str, path: &'static str| {
            http.post(format!(
                "http://localhost:{port}/api/w/{W}/scripts/create?skip_ci_tests=true"
            ))
            .bearer_auth(token)
            .json(&NewScript { language: ScriptLang::Bun, ..quick_ns(content, path, None) })
            .send()
        };
        let admin_item = "u/test-user/admin_item";
        let test_path = "u/test-user-2/ci_check";

        deploy(
            "SECRET_TOKEN",
            "export function main() { return 1 }",
            admin_item,
        )
        .await?
        .error_for_status()?;
        let dropped = deploy(
            "SECRET_TOKEN_2",
            "// test: script/u/test-user/admin_item\nexport function main() { return true }",
            "u/test-user-2/ci_dropped",
        )
        .await?
        .error_for_status()?;
        let warning = dropped
            .headers()
            .get("x-windmill-warning")
            .and_then(|v| v.to_str().ok())
            .unwrap_or_default()
            .to_string();
        assert!(
            warning.contains("script/u/test-user/admin_item"),
            "{warning}"
        );
        let stored = sqlx::query_scalar::<_, i64>(
            "SELECT count(*) FROM ci_test_reference WHERE workspace_id = $1 AND tested_item_path = $2",
        )
        .bind(W)
        .bind(admin_item)
        .fetch_one(&db)
        .await?;
        assert_eq!(stored, 0, "stored a reference its deployer cannot write");
        let kept = deploy(
            "SECRET_TOKEN_2",
            "// test: script/u/test-user-2/**\nexport function main() { return true }",
            test_path,
        )
        .await?
        .error_for_status()?;
        assert!(kept.headers().get("x-windmill-warning").is_none());

        sqlx::query(
            "INSERT INTO ci_test_reference \
             (workspace_id, test_script_path, test_script_hash, tested_item_path, tested_item_kind) \
             SELECT workspace_id, path, hash, $3, 'script' FROM script \
             WHERE workspace_id = $1 AND path = $2",
        )
        .bind(W)
        .bind(test_path)
        .bind(admin_item)
        .execute(&db)
        .await?;
        let runs =
            windmill_dep_map::ci_tests::trigger_ci_tests_for_item(&db, W, admin_item, "script")
                .await?;
        assert!(
            runs.job_ids.is_empty(),
            "ran a test naming an item its author cannot write"
        );
        assert_eq!(runs.skipped.len(), 1);
        let panel = ci_test_panel(port, W, admin_item).await?;
        assert!(
            panel[0]
                .1
                .as_deref()
                .is_some_and(|r| r.contains("Give u/test-user-2 write access")),
            "{panel:?}"
        );

        deploy(
            "SECRET_TOKEN",
            "export function main() { return 2 }",
            "u/test-user-2/own_item",
        )
        .await?
        .error_for_status()?;
        let runs = windmill_dep_map::ci_tests::trigger_ci_tests_for_item(
            &db,
            W,
            "u/test-user-2/own_item",
            "script",
        )
        .await?;
        assert_eq!(runs.job_ids.len(), 1, "skipped: {:?}", runs.skipped);
        let permissioned_as =
            sqlx::query_scalar::<_, String>("SELECT permissioned_as FROM v2_job WHERE id = $1")
                .bind(runs.job_ids[0])
                .fetch_one(&db)
                .await?;
        assert_eq!(permissioned_as, "u/test-user-2");

        Ok(())
    }

    /// A pattern spanning several folders is kept for anyone and runs for each matched item
    /// its test's identity can write: an admin's for every folder, a member's only for the
    /// folders they can write, and nothing elsewhere, the suite included.
    #[sqlx::test(fixtures("base"))]
    async fn test_ci_test_pattern_across_folders(db: Pool<Postgres>) -> anyhow::Result<()> {
        const W: &str = "test-workspace";
        let (_client, port, _s) = init_client(db.clone()).await;
        let http = reqwest::Client::new();
        let deploy = |token: &'static str, content: &'static str, path: &'static str| {
            http.post(format!(
                "http://localhost:{port}/api/w/{W}/scripts/create?skip_ci_tests=true"
            ))
            .bearer_auth(token)
            .json(&NewScript { language: ScriptLang::Bun, ..quick_ns(content, path, None) })
            .send()
        };
        sqlx::query(
            "INSERT INTO folder (workspace_id, name, display_name, owners, extra_perms) VALUES \
             ($1, 'shared', 'shared', '{u/test-user}', '{\"u/test-user-2\": true}'), \
             ($1, 'locked', 'locked', '{u/test-user}', '{}')",
        )
        .bind(W)
        .execute(&db)
        .await?;
        for path in ["f/shared/item", "f/locked/item"] {
            deploy("SECRET_TOKEN", "export function main() { return 1 }", path)
                .await?
                .error_for_status()?;
        }
        let warning = |r: &reqwest::Response| {
            r.headers()
                .get("x-windmill-warning")
                .and_then(|v| v.to_str().ok())
                .map(str::to_string)
        };

        let admin = deploy(
            "SECRET_TOKEN",
            "// test: script/f/**\nexport function main() { return true }",
            "u/test-user/ci_all_folders",
        )
        .await?
        .error_for_status()?;
        assert_eq!(warning(&admin), None);
        let member = deploy(
            "SECRET_TOKEN_2",
            "// test: script/f/**\nexport function main() { return true }",
            "u/test-user-2/ci_all_folders",
        )
        .await?
        .error_for_status()?;
        assert_eq!(warning(&member), None);

        let runs_as = |job_ids: Vec<uuid::Uuid>| {
            sqlx::query_scalar::<_, String>(
                "SELECT permissioned_as FROM v2_job WHERE id = ANY($1) ORDER BY permissioned_as",
            )
            .bind(job_ids)
            .fetch_all(&db)
        };
        let runs = windmill_dep_map::ci_tests::trigger_ci_tests_for_item(
            &db,
            W,
            "f/shared/item",
            "script",
        )
        .await?;
        assert!(runs.skipped.is_empty(), "{:?}", runs.skipped);
        assert_eq!(
            runs_as(runs.job_ids).await?,
            ["u/test-user", "u/test-user-2"]
        );

        let runs = windmill_dep_map::ci_tests::trigger_ci_tests_for_item(
            &db,
            W,
            "f/locked/item",
            "script",
        )
        .await?;
        assert_eq!(runs_as(runs.job_ids).await?, ["u/test-user"]);
        // The member's pattern does not test an item they cannot write: not reported as
        // skipped on a deploy, nor listed in the item's panel.
        assert!(runs.skipped.is_empty(), "{:?}", runs.skipped);
        assert_eq!(
            ci_test_panel(port, W, "f/locked/item").await?,
            [("u/test-user/ci_all_folders".to_string(), None)]
        );

        let suite = windmill_dep_map::ci_tests::trigger_all_ci_tests(&db, W).await?;
        assert!(suite.skipped.is_empty(), "{:?}", suite.skipped);
        assert_eq!(suite.job_ids.len(), 3);

        Ok(())
    }

    /// A batch changing two items queues a test naming both once per item, and a `test once:`
    /// test naming both once, with no trigger, which both items report as their result.
    #[sqlx::test(fixtures("base"))]
    async fn test_ci_test_once_runs_once_per_batch(db: Pool<Postgres>) -> anyhow::Result<()> {
        const W: &str = "test-workspace";
        let (_client, port, _s) = init_client(db.clone()).await;
        let http = reqwest::Client::new();
        for (content, path) in [
            ("export function main() { return 1 }", "u/test-user/item_a"),
            ("export function main() { return 2 }", "u/test-user/item_b"),
            (
                "// test:\n// script/u/test-user/item_a\n// script/u/test-user/item_b\nexport function main() { return true }",
                "u/test-user/ci_per_item",
            ),
            (
                "// test once:\n// script/u/test-user/item_a\n// script/u/test-user/item_b\nexport function main() { return true }",
                "u/test-user/ci_once",
            ),
        ] {
            http.post(format!(
                "http://localhost:{port}/api/w/{W}/scripts/create?skip_ci_tests=true"
            ))
            .bearer_auth("SECRET_TOKEN")
            .json(&NewScript { language: ScriptLang::Bun, ..quick_ns(content, path, None) })
            .send()
            .await?
            .error_for_status()?;
        }

        let items: Vec<windmill_dep_map::ci_tests::CiTestBatchItem> = ["item_a", "item_b"]
            .iter()
            .map(|p| windmill_dep_map::ci_tests::CiTestBatchItem {
                kind: "script".to_string(),
                path: format!("u/test-user/{p}"),
            })
            .collect();
        let runs = windmill_dep_map::ci_tests::trigger_ci_tests_for_items(&db, W, &items).await?;
        assert!(runs.skipped.is_empty(), "{:?}", runs.skipped);
        let queued = sqlx::query!(
            "SELECT runnable_path AS \"path!\", trigger FROM v2_job WHERE id = ANY($1) \
             ORDER BY runnable_path, trigger",
            &runs.job_ids
        )
        .fetch_all(&db)
        .await?
        .into_iter()
        .map(|r| (r.path, r.trigger))
        .collect::<Vec<_>>();
        assert_eq!(
            queued,
            [
                ("u/test-user/ci_once".to_string(), None),
                (
                    "u/test-user/ci_per_item".to_string(),
                    Some("script/u/test-user/item_a".to_string())
                ),
                (
                    "u/test-user/ci_per_item".to_string(),
                    Some("script/u/test-user/item_b".to_string())
                ),
            ]
        );
        let once_job = sqlx::query_scalar!(
            "SELECT id FROM v2_job WHERE id = ANY($1) AND runnable_path = 'u/test-user/ci_once'",
            &runs.job_ids
        )
        .fetch_one(&db)
        .await?;

        for item in ["item_a", "item_b"] {
            let panel = http
                .get(format!(
                    "http://localhost:{port}/api/w/{W}/scripts/ci_test_results/script/u/test-user/{item}"
                ))
                .bearer_auth("SECRET_TOKEN")
                .send()
                .await?
                .error_for_status()?
                .json::<Vec<serde_json::Value>>()
                .await?;
            let once = panel
                .iter()
                .find(|r| r["test_script_path"] == "u/test-user/ci_once")
                .expect("the once test is listed");
            assert_eq!(once["job_id"], once_job.to_string(), "{item}");
        }

        let batch = http
            .post(format!(
                "http://localhost:{port}/api/w/{W}/scripts/ci_test_results_batch"
            ))
            .bearer_auth("SECRET_TOKEN")
            .json(&serde_json::json!({ "items": items
                .iter()
                .map(|i| serde_json::json!({ "kind": i.kind, "path": i.path }))
                .collect::<Vec<_>>() }))
            .send()
            .await?
            .error_for_status()?
            .json::<HashMap<String, Vec<serde_json::Value>>>()
            .await?;
        for (item, results) in &batch {
            let once = results
                .iter()
                .find(|r| r["test_script_path"] == "u/test-user/ci_once")
                .expect("the once test is listed");
            assert_eq!(once["job_id"], once_job.to_string(), "{item}");
        }
        assert_eq!(batch.len(), 2);

        Ok(())
    }

    /// In a fork, a test still at the version copied from the parent runs as the fork's
    /// owner; a version deployed in the fork runs as its own deployer.
    #[sqlx::test(fixtures("base"))]
    async fn test_ci_test_in_fork_runs_parent_version_as_owner(
        db: Pool<Postgres>,
    ) -> anyhow::Result<()> {
        const W: &str = "test-workspace";
        const FORK: &str = "test-fork";
        let (_client, port, _s) = init_client(db.clone()).await;
        let http = reqwest::Client::new();
        for (content, path) in [
            (
                "export function main() { return 1 }",
                "u/test-user-2/forked_item",
            ),
            (
                "// test: script/u/test-user-2/forked_item\nexport function main() { return true }",
                "u/test-user/ci_parent",
            ),
        ] {
            http.post(format!(
                "http://localhost:{port}/api/w/{W}/scripts/create?skip_ci_tests=true"
            ))
            .bearer_auth("SECRET_TOKEN")
            .json(&NewScript { language: ScriptLang::Bun, ..quick_ns(content, path, None) })
            .send()
            .await?
            .error_for_status()?;
        }

        // A fork as created by test-user-2, who is its only member.
        for q in [
            "INSERT INTO workspace (id, name, owner, parent_workspace_id) \
             VALUES ('test-fork', 'test-fork', 'test2@windmill.dev', 'test-workspace')",
            "INSERT INTO workspace_settings (workspace_id) VALUES ('test-fork')",
            "INSERT INTO usr (workspace_id, email, username, is_admin, role) \
             VALUES ('test-fork', 'test2@windmill.dev', 'test-user-2', false, 'User')",
            "CREATE TABLE fork_script AS SELECT * FROM script WHERE workspace_id = 'test-workspace'",
            "UPDATE fork_script SET workspace_id = 'test-fork'",
            "INSERT INTO script SELECT * FROM fork_script",
            "INSERT INTO ci_test_reference \
             (workspace_id, test_script_path, test_script_hash, tested_item_path, tested_item_kind) \
             SELECT 'test-fork', test_script_path, test_script_hash, tested_item_path, tested_item_kind \
             FROM ci_test_reference WHERE workspace_id = 'test-workspace'",
        ] {
            sqlx::query(q).execute(&db).await?;
        }

        let runs = windmill_dep_map::ci_tests::trigger_all_ci_tests(&db, FORK).await?;
        assert_eq!(runs.job_ids.len(), 1, "skipped: {:?}", runs.skipped);
        let permissioned_as =
            sqlx::query_scalar::<_, String>("SELECT permissioned_as FROM v2_job WHERE id = $1")
                .bind(runs.job_ids[0])
                .fetch_one(&db)
                .await?;
        assert_eq!(permissioned_as, "u/test-user-2");

        // A version deployed in the fork by someone who is not a member of it runs as them.
        sqlx::query(
            "UPDATE fork_script SET hash = hash + 1, created_at = now(), created_by = 'test-user-3' WHERE path = 'u/test-user/ci_parent'",
        )
        .execute(&db)
        .await?;
        sqlx::query(
            "INSERT INTO script SELECT * FROM fork_script WHERE path = 'u/test-user/ci_parent'",
        )
        .execute(&db)
        .await?;
        let runs = windmill_dep_map::ci_tests::trigger_all_ci_tests(&db, FORK).await?;
        assert!(runs.job_ids.is_empty());
        assert_eq!(runs.skipped.len(), 1);
        assert!(
            runs.skipped[0].reason.contains("u/test-user-3,"),
            "{:?}",
            runs.skipped
        );

        Ok(())
    }

    /// A deploy made with `skip_ci_tests` queues no test, even from its dependency job, and
    /// the batch trigger holds the tests back until that lock has landed.
    #[sqlx::test(fixtures("base"))]
    async fn test_ci_tests_deferred_to_batch(db: Pool<Postgres>) -> anyhow::Result<()> {
        let (client, port, _s) = init_client(db.clone()).await;
        let bun_ns = |content: &str, path: &str| NewScript {
            language: ScriptLang::Bun,
            ..quick_ns(content, path, None)
        };
        client
            .create_script(
                "test-workspace",
                &bun_ns(
                    "// test: script/u/test-user/batch_target\nexport function main() { return true }",
                    "u/test-user/ci_test_for_batch",
                ),
            )
            .await
            .unwrap();
        let mut completed = listen_for_completed_jobs(&db).await;
        in_test_worker(&db, completed.next(), port).await;

        let http = reqwest::Client::new();
        let api = format!("http://localhost:{port}/api/w/test-workspace/scripts");
        http.post(format!("{api}/create?skip_ci_tests=true"))
            .bearer_auth("SECRET_TOKEN")
            .json(&bun_ns(
                "export function main() { return 42 }",
                "u/test-user/batch_target",
            ))
            .send()
            .await?
            .error_for_status()?;

        let trigger_batch = |defer: bool| {
            let (http, api) = (&http, &api);
            async move {
                http.post(format!("{api}/trigger_ci_tests_batch"))
                    .bearer_auth("SECRET_TOKEN")
                    .json(&serde_json::json!({
                        "items": [{ "kind": "script", "path": "u/test-user/batch_target" }],
                        "defer": defer
                    }))
                    .send()
                    .await?
                    .error_for_status()?
                    .json::<serde_json::Value>()
                    .await
            }
        };
        let ci_jobs = || {
            sqlx::query_scalar!(
                "SELECT count(*) FROM v2_job WHERE workspace_id = 'test-workspace' \
                 AND trigger_kind = 'ci_test'"
            )
            .fetch_one(&db)
        };

        let pending = trigger_batch(false).await?;
        assert_eq!(
            pending["pending"],
            serde_json::json!(["u/test-user/batch_target"])
        );
        assert_eq!(pending["job_ids"], serde_json::json!([]));

        let mut completed = listen_for_completed_jobs(&db).await;
        in_test_worker(&db, completed.next(), port).await;
        tokio::time::sleep(std::time::Duration::from_secs(1)).await;
        assert_eq!(
            ci_jobs().await?,
            Some(0),
            "the lock generation queued a CI test"
        );

        let triggered = trigger_batch(false).await?;
        assert_eq!(triggered["pending"], serde_json::json!([]));
        assert_eq!(triggered["job_ids"].as_array().map(|a| a.len()), Some(1));
        assert_eq!(ci_jobs().await?, Some(1));

        // Handed to the server, the same batch waits for a lock job, then is queued once.
        let lock_job = uuid::Uuid::new_v4();
        sqlx::query!(
            "WITH j AS (INSERT INTO v2_job (id, workspace_id, kind, runnable_path) \
                 VALUES ($1, 'test-workspace', 'dependencies', 'u/test-user/batch_target')) \
             INSERT INTO v2_job_queue (id, workspace_id, scheduled_for) \
             VALUES ($1, 'test-workspace', now())",
            lock_job
        )
        .execute(&db)
        .await?;
        let deferred = trigger_batch(true).await?;
        assert_eq!(deferred["deferred"], serde_json::json!(true));
        let poll = std::time::Duration::from_secs(3);
        tokio::time::sleep(poll).await;
        assert_eq!(ci_jobs().await?, Some(1), "queued before the lock landed");
        sqlx::query!("DELETE FROM v2_job_queue WHERE id = $1", lock_job)
            .execute(&db)
            .await?;
        tokio::time::sleep(poll * 2).await;
        assert_eq!(ci_jobs().await?, Some(2));

        // A flow that shares the tested script's path and failed to lock is not what is tested.
        sqlx::query(
            "INSERT INTO flow (workspace_id, path, summary, description, value, edited_by, lock_error_logs) \
             VALUES ('test-workspace', 'u/test-user/batch_target', '', '', '{\"modules\": []}', 'test-user', 'failed')",
        )
        .execute(&db)
        .await?;
        assert_eq!(
            trigger_batch(false).await?["lock_failed"],
            serde_json::json!([])
        );
        // Running the script by path would run the version before the one left without a lock.
        sqlx::query(
            "UPDATE script SET lock = NULL \
             WHERE workspace_id = 'test-workspace' AND path = 'u/test-user/batch_target'",
        )
        .execute(&db)
        .await?;
        let unlocked = trigger_batch(false).await?;
        assert_eq!(
            unlocked["lock_failed"],
            serde_json::json!(["u/test-user/batch_target"])
        );
        let queued = ci_jobs().await?;

        // Archiving cancels the lock jobs a batch waits for, which must not release its tests.
        sqlx::query!("UPDATE workspace SET deleted = true WHERE id = 'test-workspace'")
            .execute(&db)
            .await?;
        let batch = vec![windmill_dep_map::ci_tests::CiTestBatchItem {
            kind: "script".to_string(),
            path: "u/test-user/batch_target".to_string(),
        }];
        windmill_dep_map::ci_tests::queue_ci_tests_once_locked(&db, "test-workspace", batch)
            .await?;
        assert_eq!(ci_jobs().await?, queued, "an archived workspace ran tests");

        Ok(())
    }

    /// A test script relocked because something it imports changed runs again on its new
    /// version: a run queued when the tested item's relock landed is pinned to the test's
    /// previous lock. The tested item is a resource so that the dependencies change relocks
    /// the test script alone, and nothing but its own relock can queue the run.
    #[sqlx::test(fixtures("base", "ci_test_relock"))]
    async fn test_ci_test_reruns_after_its_own_relock(db: Pool<Postgres>) -> anyhow::Result<()> {
        const W: &str = "ci-test-relock";
        let (client, port, _s) = init_client(db.clone()).await;
        let http = reqwest::Client::new();
        let set_deps = |content: &'static str| {
            let http = http.clone();
            async move {
                http.post(format!(
                    "http://localhost:{port}/api/w/{W}/workspace_dependencies/create"
                ))
                .bearer_auth("SECRET_TOKEN")
                .json(&serde_json::json!({
                    "workspace_id": W, "language": "bun", "content": content
                }))
                .send()
                .await?
                .error_for_status()
            }
        };
        let bun_ns = |content: &str, path: &str| NewScript {
            language: ScriptLang::Bun,
            ..quick_ns(content, path, None)
        };
        let test_path = "u/test-user/ci_test_relocked";
        let latest_test_hash = || {
            sqlx::query_scalar::<_, i64>(
                "SELECT hash FROM script WHERE workspace_id = $1 AND path = $2 \
                 ORDER BY created_at DESC LIMIT 1",
            )
            .bind(W)
            .bind(test_path)
            .fetch_one(&db)
        };

        set_deps(r#"{"dependencies":{}}"#).await?;
        client
            .create_script(
                W,
                &bun_ns(
                    "// test: resource/u/test-user/relock_target\nexport function main() { return true }",
                    test_path,
                ),
            )
            .await
            .unwrap();
        let mut completed = listen_for_completed_jobs(&db).await;
        in_test_worker(&db, completed.next(), port).await;
        let before = latest_test_hash().await?;

        set_deps(r#"{"dependencies":{},"private":true}"#).await?;
        let relocked = async {
            for _ in 0..100 {
                tokio::time::sleep(std::time::Duration::from_millis(500)).await;
                let queued = sqlx::query_scalar::<_, i64>(
                    "SELECT count(*) FROM v2_job_queue q JOIN v2_job j ON j.id = q.id \
                     WHERE q.workspace_id = $1 AND j.kind = 'dependencies'",
                )
                .bind(W)
                .fetch_one(&db)
                .await
                .unwrap();
                if queued == 0 && latest_test_hash().await.unwrap() != before {
                    return;
                }
            }
        };
        in_test_worker(&db, relocked, port).await;
        let after = latest_test_hash().await?;
        assert_ne!(after, before, "the test script was not relocked");
        tokio::time::sleep(std::time::Duration::from_secs(1)).await;

        let runs_on_new_version = sqlx::query_scalar::<_, i64>(
            "SELECT count(*) FROM v2_job WHERE workspace_id = $1 \
             AND trigger_kind = 'ci_test' AND runnable_path = $2 AND runnable_id = $3",
        )
        .bind(W)
        .bind(test_path)
        .bind(after)
        .fetch_one(&db)
        .await?;
        assert_eq!(
            runs_on_new_version, 1,
            "no CI test run on the relocked test"
        );

        Ok(())
    }

    /// Workspace dependencies queue their dependents' relocks after the push has returned, so
    /// the batch trigger holds the tests back until then rather than running them on the
    /// previous locks.
    #[sqlx::test(fixtures("base", "ci_test_batch_deps"))]
    async fn test_ci_tests_batch_waits_for_workspace_dependencies(
        db: Pool<Postgres>,
    ) -> anyhow::Result<()> {
        const W: &str = "ci-test-batch-deps";
        let (client, port, _s) = init_client(db.clone()).await;
        let http = reqwest::Client::new();
        let api = format!("http://localhost:{port}/api/w/{W}");
        for (content, path) in [
            (
                "// test: script/u/test-user/deps_target\nexport function main() { return true }",
                "u/test-user/ci_test_for_deps",
            ),
            (
                "export function main() { return 42 }",
                "u/test-user/deps_target",
            ),
        ] {
            client
                .create_script(
                    W,
                    &NewScript { language: ScriptLang::Bun, ..quick_ns(content, path, None) },
                )
                .await
                .unwrap();
            let mut completed = listen_for_completed_jobs(&db).await;
            in_test_worker(&db, completed.next(), port).await;
        }

        // The first unnamed dependencies of a workspace queue the relocks after a delay.
        http.post(format!("{api}/workspace_dependencies/create"))
            .bearer_auth("SECRET_TOKEN")
            .json(&serde_json::json!({
                "workspace_id": W, "language": "bun", "content": r#"{"dependencies":{}}"#
            }))
            .send()
            .await?
            .error_for_status()?;

        let outcome = http
            .post(format!("{api}/scripts/trigger_ci_tests_batch"))
            .bearer_auth("SECRET_TOKEN")
            .json(&serde_json::json!({
                "items": [{ "kind": "script", "path": "u/test-user/deps_target" }]
            }))
            .send()
            .await?
            .error_for_status()?
            .json::<serde_json::Value>()
            .await?;
        assert!(
            outcome["pending"]
                .as_array()
                .is_some_and(|p| p.contains(&serde_json::json!("dependencies/package.json"))),
            "the dependencies push is not pending: {outcome}"
        );
        assert_eq!(outcome["job_ids"], serde_json::json!([]));

        Ok(())
    }
}
