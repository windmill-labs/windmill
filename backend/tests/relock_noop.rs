// These pin language-independent behaviour, and Python is the cheapest runtime that still
// generates a real lock out of relative imports, so the whole file needs that feature.
#![cfg(feature = "python")]

use sqlx::{Pool, Postgres};
use tokio_stream::StreamExt;
use windmill_api_client::types::NewScript;
use windmill_common::scripts::{deploy_relocked_version, fetch_script_for_update};
use windmill_test_utils::*;

const W: &str = "test-workspace";

/// Budget for one wait below, counted completions and drain together. Even against a cold cache
/// these settle in a few seconds, so it only bounds a step that is stuck, and it stays under the
/// 60s cap `in_test_worker` puts on the whole body so the panic names what was being waited on
/// rather than surfacing as a worker timeout.
const WAIT_BUDGET: std::time::Duration = std::time::Duration::from_secs(30);

/// How often the waits below re-check. The drain reads the queue once per completion it waits
/// this long for, so it doubles as the floor on one turn of that loop.
const POLL: std::time::Duration = std::time::Duration::from_millis(20);

const A: &str = "def main():\n    return 'a'\n";
const A_COMMENTED: &str = "# same dependencies, different content\ndef main():\n    return 'a'\n";
const A_WITH_TINY: &str = "import tiny\n\ndef main():\n    return 'a'\n";
const B: &str = "from f.rel.a import main as a\n\ndef main():\n    return 'b' + a()\n";
const B_UNLOCKABLE: &str =
    "import wm_no_such_package_0\nfrom f.rel.a import main as a\n\ndef main():\n    return 'b' + a()\n";
const C: &str = "from f.rel.b import main as b\n\ndef main():\n    return 'c' + b()\n";

fn py_script(path: &str, content: &str, parent_hash: Option<String>) -> NewScript {
    NewScript {
        draft_only: None,
        content: content.into(),
        language: windmill_api_client::types::ScriptLang::Python3,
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
        schema: std::collections::HashMap::new(),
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

#[derive(sqlx::FromRow, Debug)]
struct Version {
    hash: i64,
    archived: bool,
    lock: Option<String>,
    created_at: chrono::DateTime<chrono::Utc>,
}

/// Every version of `path`, oldest first.
async fn versions(db: &Pool<Postgres>, path: &str) -> Vec<Version> {
    sqlx::query_as(
        "SELECT hash, archived, lock, created_at FROM script
         WHERE workspace_id = $1 AND path = $2 ORDER BY created_at",
    )
    .bind(W)
    .bind(path)
    .fetch_all(db)
    .await
    .unwrap()
}

fn live(versions: &[Version]) -> &Version {
    versions.iter().rev().find(|v| !v.archived).unwrap()
}

/// `(path, status, logs)` of every dependency job created after `since`, in completion order.
async fn dependency_jobs_since(
    db: &Pool<Postgres>,
    since: chrono::DateTime<chrono::Utc>,
) -> Vec<(String, String, String)> {
    sqlx::query_as(
        "SELECT j.runnable_path, c.status::text, COALESCE(l.logs, '') FROM v2_job_completed c
         JOIN v2_job j ON j.id = c.id
         LEFT JOIN job_logs l ON l.job_id = c.id
         WHERE j.kind = 'dependencies' AND j.created_at > $1
         ORDER BY c.started_at",
    )
    .bind(since)
    .fetch_all(db)
    .await
    .unwrap()
}

async fn wait_for_jobs(
    db: &Pool<Postgres>,
    completed: &mut (impl futures::Stream<Item = uuid::Uuid> + Unpin),
    count: usize,
) {
    let deadline = tokio::time::Instant::now() + WAIT_BUDGET;
    for i in 0..count {
        tokio::time::timeout_at(deadline, completed.next())
            .await
            .unwrap_or_else(|_| panic!("only {i} of {count} jobs completed"));
    }
    // Then let anything else that was queued run out, so a job the assertions say must not
    // exist would have shown up here. A dependency job queues its fan-out before it completes,
    // so an empty queue is a fixpoint rather than a lull.
    loop {
        while let Ok(Some(_)) = tokio::time::timeout(POLL, completed.next()).await {}
        let queued: i64 = sqlx::query_scalar("SELECT count(*) FROM v2_job_queue")
            .fetch_one(db)
            .await
            .unwrap();
        if queued == 0 {
            return;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "the queue never emptied"
        );
    }
}

/// A redeploy of an imported script whose dependencies did not move relocks its importer,
/// and that relock must deploy nothing: no new version, and no dependency job for the
/// importer's own importers. A redeploy that does change the dependencies still walks the
/// whole chain with a new version at each step.
#[sqlx::test(fixtures("base"))]
async fn relative_import_relock_deploys_only_when_the_lock_changed(
    db: Pool<Postgres>,
) -> anyhow::Result<()> {
    std::env::set_var("DEPENDENCY_JOB_DEBOUNCE_DELAY", "0");
    let (client, port, _s) = init_client(db.clone()).await;
    let mut completed = listen_for_completed_jobs(&db).await;

    in_test_worker(
        &db,
        async {
            // One at a time: each deploy's dependency job records the importer's edges, and an
            // importer whose edges are recorded is what a later relock of it can skip on.
            for (path, content) in [("f/rel/a", A), ("f/rel/b", B), ("f/rel/c", C)] {
                client
                    .create_script(W, &py_script(path, content, None))
                    .await
                    .unwrap();
                wait_for_jobs(&db, &mut completed, 1).await;
            }
            let b_before = versions(&db, "f/rel/b").await;
            let c_before = versions(&db, "f/rel/c").await;
            assert_eq!(b_before.len(), 1);
            assert_eq!(c_before.len(), 1);

            // Content-only change on the leaf.
            let since = chrono::Utc::now();
            let a_hash = live(&versions(&db, "f/rel/a").await).hash;
            client
                .create_script(
                    W,
                    &py_script("f/rel/a", A_COMMENTED, Some(format!("{a_hash:016x}"))),
                )
                .await
                .unwrap();
            wait_for_jobs(&db, &mut completed, 2).await;

            let jobs = dependency_jobs_since(&db, since).await;
            let paths: Vec<&str> = jobs.iter().map(|(p, _, _)| p.as_str()).collect();
            assert_eq!(
                paths,
                ["f/rel/a", "f/rel/b"],
                "the leaf's own job and one no-op relock of its importer, and nothing for c"
            );
            assert!(
                jobs[1]
                    .2
                    .contains("Lock unchanged: no new version deployed"),
                "b's relock should have found its lock unchanged: {}",
                jobs[1].2
            );
            let b_after = versions(&db, "f/rel/b").await;
            let c_after = versions(&db, "f/rel/c").await;
            assert_eq!(
                b_after.len(),
                1,
                "an unchanged relock must not mint a version"
            );
            assert_eq!(live(&b_after).hash, live(&b_before).hash);
            assert_eq!(c_after.len(), 1);
            assert_eq!(live(&c_after).hash, live(&c_before).hash);

            // A dependency change on the leaf.
            let since = chrono::Utc::now();
            let a_hash = live(&versions(&db, "f/rel/a").await).hash;
            client
                .create_script(
                    W,
                    &py_script("f/rel/a", A_WITH_TINY, Some(format!("{a_hash:016x}"))),
                )
                .await
                .unwrap();
            wait_for_jobs(&db, &mut completed, 3).await;

            let jobs = dependency_jobs_since(&db, since).await;
            let paths: Vec<&str> = jobs.iter().map(|(p, _, _)| p.as_str()).collect();
            assert_eq!(paths, ["f/rel/a", "f/rel/b", "f/rel/c"]);
            for path in ["f/rel/b", "f/rel/c"] {
                let vs = versions(&db, path).await;
                assert_eq!(
                    vs.len(),
                    2,
                    "{path}: a changed relock deploys a new version"
                );
                assert!(
                    vs[0].archived && !vs[1].archived,
                    "{path}: parent archived, child live"
                );
                assert!(vs[0].created_at < vs[1].created_at, "{path}: lineage order");
                assert!(
                    vs[1].lock.as_deref().unwrap_or("").contains("tiny"),
                    "{path}: the new version carries the new lock: {:?}",
                    vs[1].lock
                );
            }
        },
        port,
    )
    .await;

    Ok(())
}

/// An importer whose latest version failed to lock has no lock a relock could keep: the one of
/// the version before it was generated from other code, and handing it over would clear the
/// failure and make runs resolve to a version whose dependencies were never installed.
#[sqlx::test(fixtures("base"))]
async fn relock_of_a_version_that_failed_to_lock_does_not_reuse_an_older_lock(
    db: Pool<Postgres>,
) -> anyhow::Result<()> {
    std::env::set_var("DEPENDENCY_JOB_DEBOUNCE_DELAY", "0");
    let (client, port, _s) = init_client(db.clone()).await;
    let mut completed = listen_for_completed_jobs(&db).await;

    in_test_worker(
        &db,
        async {
            for (path, content) in [("f/rel/a", A), ("f/rel/b", B)] {
                client
                    .create_script(W, &py_script(path, content, None))
                    .await
                    .unwrap();
                wait_for_jobs(&db, &mut completed, 1).await;
            }
            // A fork shares the hash of `b`'s failed version but has a lock for it. Rewriting the
            // original last makes an unscoped read of that hash find the fork's row first.
            let plant_fork = async || {
                sqlx::raw_sql(
                    "INSERT INTO workspace (id, name, owner) VALUES ('fork', 'fork', 'test-user');
                     INSERT INTO script (workspace_id, hash, path, summary, description, content,
                         created_by, language, lock)
                     SELECT 'fork', hash, path, summary, description, content, created_by,
                         language, '# of the fork' FROM script
                     WHERE path = 'f/rel/b' AND NOT archived;
                     UPDATE script SET lock_error_logs = 'first failure' WHERE workspace_id = 'test-workspace'
                         AND path = 'f/rel/b' AND NOT archived;",
                )
                .execute(&db)
                .await
                .unwrap();
            };
            for (path, content, jobs) in [("f/rel/b", B_UNLOCKABLE, 1), ("f/rel/a", A_COMMENTED, 2)]
            {
                let parent = live(&versions(&db, path).await).hash;
                client
                    .create_script(W, &py_script(path, content, Some(format!("{parent:016x}"))))
                    .await
                    .unwrap();
                wait_for_jobs(&db, &mut completed, jobs).await;
                if path == "f/rel/b" {
                    plant_fork().await;
                }
            }

            let b = versions(&db, "f/rel/b").await;
            assert_eq!(
                live(&b).lock,
                None,
                "b was given a lock it never had: {b:?}"
            );
            assert_eq!(b.len(), 2, "failing again must not mint a version: {b:?}");
            let error: Option<String> = sqlx::query_scalar(
                "SELECT lock_error_logs FROM script WHERE workspace_id = $1 AND hash = $2",
            )
            .bind(W)
            .bind(live(&b).hash)
            .fetch_one(&db)
            .await
            .unwrap();
            assert!(
                error.as_deref().is_some_and(|e| e != "first failure"),
                "the error must be the one of the last attempt: {error:?}"
            );
            assert_eq!(
                windmill_common::get_latest_script_hash(&db, "f/rel/b", W)
                    .await
                    .unwrap(),
                Some(b[0].hash),
                "runs keep resolving to the version that locked"
            );
        },
        port,
    )
    .await;

    Ok(())
}

/// A version still waiting for its first lock has its own dependency job to say whether it locks:
/// a relock of it that fails must not mark it as failed.
#[sqlx::test(fixtures("base"))]
async fn failed_relock_leaves_a_version_waiting_for_its_first_lock_alone(
    db: Pool<Postgres>,
) -> anyhow::Result<()> {
    std::env::set_var("DEPENDENCY_JOB_DEBOUNCE_DELAY", "0");
    let (client, port, _s) = init_client(db.clone()).await;
    let mut completed = listen_for_completed_jobs(&db).await;

    in_test_worker(
        &db,
        async {
            for (path, content) in [("f/rel/a", A), ("f/rel/b", B)] {
                client
                    .create_script(W, &py_script(path, content, None))
                    .await
                    .unwrap();
                wait_for_jobs(&db, &mut completed, 1).await;
            }
            sqlx::query("UPDATE script SET lock = NULL, content = $1 WHERE path = 'f/rel/b'")
                .bind(B_UNLOCKABLE)
                .execute(&db)
                .await
                .unwrap();
            let since = chrono::Utc::now();
            let a_hash = live(&versions(&db, "f/rel/a").await).hash;
            client
                .create_script(
                    W,
                    &py_script("f/rel/a", A_COMMENTED, Some(format!("{a_hash:016x}"))),
                )
                .await
                .unwrap();
            wait_for_jobs(&db, &mut completed, 2).await;

            let jobs = dependency_jobs_since(&db, since).await;
            assert_eq!(
                (jobs[1].0.as_str(), jobs[1].1.as_str()),
                ("f/rel/b", "failure")
            );
            let errors: Vec<Option<String>> =
                sqlx::query_scalar("SELECT lock_error_logs FROM script WHERE path = 'f/rel/b'")
                    .fetch_all(&db)
                    .await
                    .unwrap();
            assert_eq!(
                errors,
                [None],
                "b must still be the one version, without an error"
            );
        },
        port,
    )
    .await;

    Ok(())
}

/// A relock that has to wait on its head's row lock, because a deploy of the same path holds
/// it, must find the version that deploy left and requeue itself for it rather than fail. The
/// blocked statement re-checks only the row it selected, which the deploy archived, and comes
/// back empty; the successor is only visible to a fresh read.
#[sqlx::test(fixtures("base"))]
async fn relock_waiting_on_a_deploy_requeues_for_its_successor(
    db: Pool<Postgres>,
) -> anyhow::Result<()> {
    std::env::set_var("DEPENDENCY_JOB_DEBOUNCE_DELAY", "0");
    let (client, port, _s) = init_client(db.clone()).await;
    let mut completed = listen_for_completed_jobs(&db).await;

    in_test_worker(
        &db,
        async {
            for (path, content) in [("f/rel/a", A), ("f/rel/b", B)] {
                client
                    .create_script(W, &py_script(path, content, None))
                    .await
                    .unwrap();
                wait_for_jobs(&db, &mut completed, 1).await;
            }

            // A deploy of b that holds its head's row lock for as long as this transaction lives.
            let mut deploy = db.begin().await.unwrap();
            let head = fetch_script_for_update("f/rel/b", W, &mut *deploy)
                .await
                .unwrap()
                .unwrap();

            let since = chrono::Utc::now();
            let a_hash = live(&versions(&db, "f/rel/a").await).hash;
            client
                .create_script(
                    W,
                    &py_script("f/rel/a", A_COMMENTED, Some(format!("{a_hash:016x}"))),
                )
                .await
                .unwrap();

            // b's relock skips generation and reaches its commit, where it waits on the lock.
            let deadline = std::time::Instant::now() + WAIT_BUDGET;
            let mut waiting = false;
            while !waiting && std::time::Instant::now() < deadline {
                waiting = sqlx::query_scalar(
                    "SELECT EXISTS (SELECT 1 FROM pg_stat_activity
                     WHERE datname = current_database() AND wait_event_type = 'Lock'
                       AND query LIKE '%FROM script WHERE path = $1%FOR UPDATE%')",
                )
                .fetch_one(&db)
                .await
                .unwrap();
                if !waiting {
                    tokio::time::sleep(POLL).await;
                }
            }
            assert!(waiting, "b's relock never reached the row lock");

            // The deploy lands: the head is archived and a successor with its own lock takes
            // its place, while the relock is still waiting.
            let lock = head.lock.clone().unwrap();
            let successor =
                deploy_relocked_version(&mut deploy, head, None, Some(&lock), None, None)
                    .await
                    .unwrap();
            deploy.commit().await.unwrap();

            // a's own job, the relock that waited, and the relock it queued for the successor.
            wait_for_jobs(&db, &mut completed, 3).await;

            let jobs = dependency_jobs_since(&db, since).await;
            let paths: Vec<&str> = jobs.iter().map(|(p, _, _)| p.as_str()).collect();
            assert_eq!(paths, ["f/rel/a", "f/rel/b", "f/rel/b"], "{jobs:?}");
            assert!(
                jobs.iter().all(|(_, status, _)| status == "success"),
                "no relock may fail on the wait: {jobs:?}"
            );
            assert!(
                jobs[1]
                    .2
                    .contains("was deployed while this lock was generated"),
                "the waiting relock should have seen the successor: {}",
                jobs[1].2
            );
            assert!(
                jobs[2]
                    .2
                    .contains("Lock unchanged: no new version deployed"),
                "the requeued relock should find the successor's lock current: {}",
                jobs[2].2
            );
            let vs = versions(&db, "f/rel/b").await;
            assert_eq!(
                vs.len(),
                2,
                "the deploy's successor and nothing else: {vs:?}"
            );
            assert_eq!(live(&vs).hash, successor);
        },
        port,
    )
    .await;

    Ok(())
}

/// A multi-file importer: on a skipped relock each module gets its own last lock back, not the
/// parent script's, so an import's content-only redeploy leaves the importer alone as well.
#[sqlx::test(fixtures("base"))]
async fn multi_file_importer_relock_is_a_no_op_too(db: Pool<Postgres>) -> anyhow::Result<()> {
    std::env::set_var("DEPENDENCY_JOB_DEBOUNCE_DELAY", "0");
    let (client, port, _s) = init_client(db.clone()).await;
    let mut completed = listen_for_completed_jobs(&db).await;

    let py = |path: &str, content: &str, parent_hash: Option<String>, with_module: bool| {
        let mut ns = py_script(path, content, parent_hash);
        if with_module {
            ns.modules = Some(std::collections::HashMap::from([(
                "helper.py".to_string(),
                serde_json::json!({
                    "content": "def greet(x):\n    return 'hi ' + x\n",
                    "language": "python3"
                }),
            )]));
        }
        ns
    };
    async fn module_lock(db: &Pool<Postgres>) -> Option<String> {
        sqlx::query_scalar(
            "SELECT modules->'helper.py'->>'lock' FROM script
             WHERE workspace_id = $1 AND path = 'f/rel/pb' AND archived = false",
        )
        .bind(W)
        .fetch_one(db)
        .await
        .unwrap()
    }

    in_test_worker(
        &db,
        async {
            client
                .create_script(W, &py("f/rel/pa", "def main():\n    return 'a'\n", None, false))
                .await
                .unwrap();
            wait_for_jobs(&db, &mut completed, 1).await;
            client
                .create_script(
                    W,
                    &py(
                        "f/rel/pb",
                        "from f.rel.pa import main as a\nfrom .helper import greet\n\ndef main():\n    return greet(a())\n",
                        None,
                        true,
                    ),
                )
                .await
                .unwrap();
            wait_for_jobs(&db, &mut completed, 1).await;
            let lock_before = module_lock(&db).await;
            assert!(lock_before.is_some(), "the module got a lock of its own on deploy");

            let since = chrono::Utc::now();
            let pa_hash = live(&versions(&db, "f/rel/pa").await).hash;
            client
                .create_script(
                    W,
                    &py(
                        "f/rel/pa",
                        "# same dependencies\ndef main():\n    return 'a'\n",
                        Some(format!("{pa_hash:016x}")),
                        false,
                    ),
                )
                .await
                .unwrap();
            wait_for_jobs(&db, &mut completed, 2).await;

            let jobs = dependency_jobs_since(&db, since).await;
            let paths: Vec<&str> = jobs.iter().map(|(p, _, _)| p.as_str()).collect();
            assert_eq!(paths, ["f/rel/pa", "f/rel/pb"], "{jobs:?}");
            assert!(
                jobs[1].2.contains("Lock unchanged: no new version deployed"),
                "the multi-file importer's relock should be a no-op: {}",
                jobs[1].2
            );
            assert_eq!(versions(&db, "f/rel/pb").await.len(), 1);
            assert_eq!(module_lock(&db).await, lock_before, "the module keeps its own lock");
        },
        port,
    )
    .await;

    Ok(())
}

/// Plants raw app `f/rel/app` with python runnables of the given contents, one of which imports
/// `f/rel/a`, as a version deployed before runnables were keyed by name: recorded under the
/// empty node id and each holding a lock already. Returns its published version.
async fn plant_raw_app_with(
    db: &Pool<Postgres>,
    runnables: &[(&str, &str)],
) -> anyhow::Result<i64> {
    let runnables: serde_json::Map<String, serde_json::Value> = runnables
        .iter()
        .map(|(id, content)| {
            let runnable = serde_json::json!({ "type": "inline", "inlineScript": {
                "content": content, "language": "python3", "lock": "# py: 3.12\n"
            }});
            (id.to_string(), runnable)
        })
        .collect();
    let app_id: i64 = sqlx::query_scalar(
        "INSERT INTO app (workspace_id, path, summary, policy, versions, extra_perms)
         VALUES ($1, 'f/rel/app', '', '{}'::jsonb, '{}', '{}'::jsonb) RETURNING id",
    )
    .bind(W)
    .fetch_one(db)
    .await?;
    let published: i64 = sqlx::query_scalar(
        "INSERT INTO app_version (app_id, value, created_by, raw_app)
         VALUES ($1, $2, 'test-user', true) RETURNING id",
    )
    .bind(app_id)
    .bind(serde_json::json!({ "runnables": runnables }))
    .fetch_one(db)
    .await?;
    sqlx::query("UPDATE app SET versions = ARRAY[$1::bigint] WHERE id = $2")
        .bind(published)
        .bind(app_id)
        .execute(db)
        .await?;
    sqlx::query(
        "INSERT INTO dependency_map (workspace_id, importer_path, importer_kind, imported_path, importer_node_id)
         VALUES ($1, 'f/rel/app', 'app', 'f/rel/a', '')",
    )
    .bind(W)
    .execute(db)
    .await?;
    Ok(published)
}

/// [`plant_raw_app_with`] a single runnable `a` importing `f/rel/a`.
async fn plant_raw_app(db: &Pool<Postgres>) -> anyhow::Result<i64> {
    plant_raw_app_with(db, &[("a", B)]).await
}

async fn app_lock(db: &Pool<Postgres>, version: i64) -> Option<String> {
    runnable_lock(db, version, "a").await
}

async fn runnable_lock(db: &Pool<Postgres>, version: i64, runnable: &str) -> Option<String> {
    sqlx::query_scalar(
        "SELECT value->'runnables'->$2->'inlineScript'->>'lock' FROM app_version WHERE id = $1",
    )
    .bind(version)
    .bind(runnable)
    .fetch_one(db)
    .await
    .unwrap()
}

const WRITTEN_MEANWHILE: &str = "# py: 3.12\n# written meanwhile\n";

/// Once an app dependency job waits on the version row `writer` holds, rewrites that row's
/// lock of runnable `a` to [`WRITTEN_MEANWHILE`] and commits.
async fn write_once_waited_on(
    db: &Pool<Postgres>,
    mut writer: sqlx::Transaction<'_, Postgres>,
    version: i64,
) {
    wait_until_blocked(db, "SELECT value FROM app_version%").await;
    sqlx::query(
        "UPDATE app_version SET value = jsonb_set(value::jsonb,
         '{runnables,a,inlineScript,lock}', to_jsonb($2::text))::json WHERE id = $1",
    )
    .bind(version)
    .bind(WRITTEN_MEANWHILE)
    .execute(&mut *writer)
    .await
    .unwrap();
    writer.commit().await.unwrap();
}

/// Waits until a statement of this test's database matching `query` waits on a row lock.
async fn wait_until_blocked(db: &Pool<Postgres>, query: &str) {
    let deadline = tokio::time::Instant::now() + WAIT_BUDGET;
    loop {
        let waiting: bool = sqlx::query_scalar(
            "SELECT EXISTS (SELECT 1 FROM pg_stat_activity
             WHERE datname = current_database() AND wait_event_type = 'Lock' AND query LIKE $1)",
        )
        .bind(query)
        .fetch_one(db)
        .await
        .unwrap();
        if waiting {
            return;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "nothing ever waited on a row lock for {query}"
        );
        tokio::time::sleep(POLL).await;
    }
}

/// Queues a dependency job of `f/rel/app` at `version`: the deploy's own when `components` is
/// `None`, else a relative-import relock of those components.
async fn push_app_dependency_job(db: &Pool<Postgres>, version: i64, components: Option<&[&str]>) {
    let payload = windmill_common::jobs::JobPayload::AppDependencies {
        path: "f/rel/app".to_string(),
        version,
        debouncing_settings: Default::default(),
    };
    let mut args = std::collections::HashMap::new();
    if let Some(components) = components {
        args.insert(
            "triggered_by_relative_import".to_string(),
            serde_json::value::to_raw_value(&true).unwrap(),
        );
        args.insert(
            "components_to_relock".to_string(),
            serde_json::value::to_raw_value(components).unwrap(),
        );
    }
    let (_, tx) = windmill_queue::push(
        db,
        windmill_queue::PushIsolationLevel::IsolatedRoot(db.clone()),
        W,
        payload,
        windmill_queue::PushArgs { args: &args, extra: None },
        "test-user",
        "test@windmill.dev",
        "u/test-user".to_string(),
        None,
        None,
        None,
        None,
        None,
        None,
        None,
        None,
        false,
        false,
        None,
        true,
        None,
        None,
        None,
        None,
        None,
        false,
        None,
        None,
        None,
        None,
    )
    .await
    .unwrap();
    tx.commit().await.unwrap();
}

/// Logs of every dependency job of `f/rel/app` created after `since`, oldest first.
async fn app_dependency_logs(
    db: &Pool<Postgres>,
    since: chrono::DateTime<chrono::Utc>,
) -> Vec<String> {
    sqlx::query_scalar(
        "SELECT COALESCE(l.logs, '') FROM v2_job j
         LEFT JOIN job_logs l ON l.job_id = j.id
         WHERE j.kind = 'appdependencies' AND j.runnable_path = 'f/rel/app' AND j.created_at > $1
         ORDER BY j.created_at",
    )
    .bind(since)
    .fetch_all(db)
    .await
    .unwrap()
}

/// A raw app runnable importing a script is relocked when that script's dependencies change,
/// and the relock lands in the version the app is served from rather than in a new one: a raw
/// app's bundle is stored under its version id.
#[sqlx::test(fixtures("base"))]
async fn raw_app_relock_rewrites_the_published_version(db: Pool<Postgres>) -> anyhow::Result<()> {
    std::env::set_var("DEPENDENCY_JOB_DEBOUNCE_DELAY", "0");
    let (client, port, _s) = init_client(db.clone()).await;
    let mut completed = listen_for_completed_jobs(&db).await;
    let published = plant_raw_app(&db).await?;

    in_test_worker(
        &db,
        async {
            client
                .create_script(W, &py_script("f/rel/a", A, None))
                .await
                .unwrap();
            wait_for_jobs(&db, &mut completed, 1).await;

            let a_hash = live(&versions(&db, "f/rel/a").await).hash;
            client
                .create_script(
                    W,
                    &py_script("f/rel/a", A_WITH_TINY, Some(format!("{a_hash:016x}"))),
                )
                .await
                .unwrap();
            wait_for_jobs(&db, &mut completed, 2).await;

            let (versions, version_rows): (Vec<i64>, i64) = sqlx::query_as(
                "SELECT versions, (SELECT count(*) FROM app_version WHERE app_id = app.id)
                 FROM app WHERE workspace_id = $1 AND path = 'f/rel/app'",
            )
            .bind(W)
            .fetch_one(&db)
            .await
            .unwrap();
            assert_eq!(versions, [published], "the relock publishes no other version");
            assert_eq!(version_rows, 1, "the relock mints no version");

            let lock = app_lock(&db, published).await;
            assert!(
                lock.as_deref().unwrap_or("").contains("tiny"),
                "the published version carries the new lock: {lock:?}"
            );

            let node_ids: Vec<String> = sqlx::query_scalar(
                "SELECT importer_node_id FROM dependency_map
                 WHERE workspace_id = $1 AND importer_path = 'f/rel/app' AND imported_path = 'f/rel/a'",
            )
            .bind(W)
            .fetch_all(&db)
            .await
            .unwrap();
            assert_eq!(node_ids, ["a"], "the runnable is recorded under its name");
        },
        port,
    )
    .await;

    Ok(())
}

/// A relock rewrites the one row every other relock of the app, and the dependency job of the
/// deploy that published it, write too. When that row changed after the relock read it, the
/// relock is discarded and queued again on what is there now, rather than overwriting it.
#[sqlx::test(fixtures("base"))]
async fn raw_app_relock_racing_a_write_requeues(db: Pool<Postgres>) -> anyhow::Result<()> {
    std::env::set_var("DEPENDENCY_JOB_DEBOUNCE_DELAY", "0");
    let (client, port, _s) = init_client(db.clone()).await;
    let mut completed = listen_for_completed_jobs(&db).await;
    let published = plant_raw_app(&db).await?;

    in_test_worker(
        &db,
        async {
            client
                .create_script(W, &py_script("f/rel/a", A, None))
                .await
                .unwrap();
            wait_for_jobs(&db, &mut completed, 1).await;

            let mut writer = db.begin().await.unwrap();
            sqlx::query("SELECT 1 FROM app_version WHERE id = $1 FOR NO KEY UPDATE")
                .bind(published)
                .execute(&mut *writer)
                .await
                .unwrap();

            let since = chrono::Utc::now();
            let a_hash = live(&versions(&db, "f/rel/a").await).hash;
            client
                .create_script(
                    W,
                    &py_script("f/rel/a", A_WITH_TINY, Some(format!("{a_hash:016x}"))),
                )
                .await
                .unwrap();

            write_once_waited_on(&db, writer, published).await;

            // The leaf's own job, the discarded relock and the one it queued.
            wait_for_jobs(&db, &mut completed, 3).await;

            let logs = app_dependency_logs(&db, since).await;
            assert_eq!(logs.len(), 2, "one relock and its requeue: {logs:?}");
            assert!(
                logs[0].contains("discarding them"),
                "the first relock was discarded: {}",
                logs[0]
            );
            let lock = app_lock(&db, published).await;
            assert!(
                lock.as_deref().unwrap_or("").contains("tiny"),
                "the queued relock regenerated the lock over the concurrent write: {lock:?}"
            );
        },
        port,
    )
    .await;

    Ok(())
}

/// The dependency job of the deploy that published a version writes the row relocks write
/// too, so it backs off the same way when that row changed after it read it.
#[sqlx::test(fixtures("base"))]
async fn app_deploy_dependency_job_racing_a_write_requeues(
    db: Pool<Postgres>,
) -> anyhow::Result<()> {
    let (_client, port, _s) = init_client(db.clone()).await;
    let mut completed = listen_for_completed_jobs(&db).await;
    let published = plant_raw_app(&db).await?;

    in_test_worker(
        &db,
        async {
            let mut writer = db.begin().await.unwrap();
            sqlx::query("SELECT 1 FROM app_version WHERE id = $1 FOR NO KEY UPDATE")
                .bind(published)
                .execute(&mut *writer)
                .await
                .unwrap();

            let since = chrono::Utc::now();
            push_app_dependency_job(&db, published, None).await;

            write_once_waited_on(&db, writer, published).await;

            // The deploy's job, and the relock it queued on backing off.
            wait_for_jobs(&db, &mut completed, 2).await;

            let logs = app_dependency_logs(&db, since).await;
            assert_eq!(logs.len(), 2, "the deploy's job and its requeue: {logs:?}");
            assert!(
                logs[0].contains("discarding them"),
                "the deploy's job backed off: {}",
                logs[0]
            );
        },
        port,
    )
    .await;

    Ok(())
}

/// A raw app runnable ships the runnables it imports as modules, and its lock covers what they
/// import, so a change to a script one of them imports relocks the importer too.
#[sqlx::test(fixtures("base"))]
async fn raw_app_relock_follows_imports_of_imported_runnables(
    db: Pool<Postgres>,
) -> anyhow::Result<()> {
    std::env::set_var("DEPENDENCY_JOB_DEBOUNCE_DELAY", "0");
    let (client, port, _s) = init_client(db.clone()).await;
    let mut completed = listen_for_completed_jobs(&db).await;
    let published = plant_raw_app_with(
        &db,
        &[
            ("a", "from .b import g\n\ndef main():\n    return g()\n"),
            ("b", "from f.rel.a import main as a\n\ndef g():\n    return a()\n\ndef main():\n    return g()\n"),
        ],
    )
    .await?;

    in_test_worker(
        &db,
        async {
            // Its relock of the app records what each runnable depends on.
            client
                .create_script(W, &py_script("f/rel/a", A, None))
                .await
                .unwrap();
            wait_for_jobs(&db, &mut completed, 1).await;

            let a_hash = live(&versions(&db, "f/rel/a").await).hash;
            client
                .create_script(
                    W,
                    &py_script("f/rel/a", A_WITH_TINY, Some(format!("{a_hash:016x}"))),
                )
                .await
                .unwrap();
            wait_for_jobs(&db, &mut completed, 2).await;

            for runnable in ["a", "b"] {
                let lock = runnable_lock(&db, published, runnable).await;
                assert!(
                    lock.as_deref().unwrap_or("").contains("tiny"),
                    "{runnable} carries the new lock: {lock:?}"
                );
            }

            // A rebuilt dependency map records the same dependencies.
            async fn app_edges(db: &Pool<Postgres>) -> Vec<(String, String)> {
                sqlx::query_as(
                    "SELECT importer_node_id, imported_path FROM dependency_map
                     WHERE workspace_id = $1 AND importer_path = 'f/rel/app' ORDER BY 1, 2",
                )
                .bind(W)
                .fetch_all(db)
                .await
                .unwrap()
            }
            let recorded = app_edges(&db).await;
            assert!(rebuild_dmap(&client).await);
            assert_eq!(app_edges(&db).await, recorded);
        },
        port,
    )
    .await;

    Ok(())
}

/// A relock superseded by a deploy relocks the version that deploy published, every component
/// of it: the deploy may rename the component the relock was for, keeping its stale lock.
#[sqlx::test(fixtures("base"))]
async fn superseded_app_relock_relocks_the_renamed_component(
    db: Pool<Postgres>,
) -> anyhow::Result<()> {
    std::env::set_var("DEPENDENCY_JOB_DEBOUNCE_DELAY", "0");
    let (client, port, _s) = init_client(db.clone()).await;
    let mut completed = listen_for_completed_jobs(&db).await;
    plant_raw_app(&db).await?;

    in_test_worker(
        &db,
        async {
            client
                .create_script(W, &py_script("f/rel/a", A, None))
                .await
                .unwrap();
            wait_for_jobs(&db, &mut completed, 1).await;

            let mut deploy = db.begin().await.unwrap();
            sqlx::query(
                "SELECT 1 FROM app WHERE workspace_id = $1 AND path = 'f/rel/app' FOR NO KEY UPDATE",
            )
            .bind(W)
            .execute(&mut *deploy)
            .await
            .unwrap();

            let a_hash = live(&versions(&db, "f/rel/a").await).hash;
            client
                .create_script(
                    W,
                    &py_script("f/rel/a", A_WITH_TINY, Some(format!("{a_hash:016x}"))),
                )
                .await
                .unwrap();

            // The relock has generated its lock for `a` and waits on the app this deploy holds,
            // which publishes `a` renamed to `b` with its old lock.
            wait_until_blocked(&db, "SELECT versions[array_upper(versions, 1)] FROM app%").await;
            let renamed: i64 = sqlx::query_scalar(
                "INSERT INTO app_version (app_id, value, created_by, raw_app)
                 SELECT app_id, json_build_object('runnables',
                     json_build_object('b', value->'runnables'->'a')), created_by, true
                 FROM app_version WHERE id = (SELECT versions[array_upper(versions, 1)] FROM app
                     WHERE workspace_id = $1 AND path = 'f/rel/app')
                 RETURNING id",
            )
            .bind(W)
            .fetch_one(&mut *deploy)
            .await
            .unwrap();
            sqlx::query(
                "UPDATE app SET versions = array_append(versions, $2)
                 WHERE workspace_id = $1 AND path = 'f/rel/app'",
            )
            .bind(W)
            .bind(renamed)
            .execute(&mut *deploy)
            .await
            .unwrap();
            deploy.commit().await.unwrap();

            // The leaf's own job, the superseded relock and the one it queued.
            wait_for_jobs(&db, &mut completed, 3).await;

            let lock = runnable_lock(&db, renamed, "b").await;
            assert!(
                lock.as_deref().unwrap_or("").contains("tiny"),
                "the renamed component carries the new lock: {lock:?}"
            );
        },
        port,
    )
    .await;

    Ok(())
}

/// A relock queued before a deploy runs on the version that deploy published, every component
/// of it: the deploy may rename the component the relock was queued for, keeping its stale lock.
#[sqlx::test(fixtures("base"))]
async fn app_relock_queued_before_a_deploy_relocks_the_renamed_component(
    db: Pool<Postgres>,
) -> anyhow::Result<()> {
    std::env::set_var("DEPENDENCY_JOB_DEBOUNCE_DELAY", "0");
    let (client, port, _s) = init_client(db.clone()).await;
    let mut completed = listen_for_completed_jobs(&db).await;
    let queued_for = plant_raw_app(&db).await?;

    in_test_worker(
        &db,
        async {
            client
                .create_script(W, &py_script("f/rel/a", A_WITH_TINY, None))
                .await
                .unwrap();
            wait_for_jobs(&db, &mut completed, 1).await;

            let renamed: i64 = sqlx::query_scalar(
                "INSERT INTO app_version (app_id, value, created_by, raw_app)
                 SELECT app_id, $2, created_by, true FROM app_version WHERE id = $1
                 RETURNING id",
            )
            .bind(queued_for)
            .bind(
                serde_json::json!({ "runnables": { "c": { "type": "inline", "inlineScript": {
                    "content": B, "language": "python3", "lock": "# py: 3.12\n"
                }}}}),
            )
            .fetch_one(&db)
            .await
            .unwrap();
            sqlx::query(
                "UPDATE app SET versions = array_append(versions, $2)
                 WHERE workspace_id = $1 AND path = 'f/rel/app'",
            )
            .bind(W)
            .bind(renamed)
            .execute(&db)
            .await
            .unwrap();

            push_app_dependency_job(&db, queued_for, Some(&["a"])).await;
            wait_for_jobs(&db, &mut completed, 1).await;

            let lock = runnable_lock(&db, renamed, "c").await;
            assert!(
                lock.as_deref().unwrap_or("").contains("tiny"),
                "the renamed component carries the new lock: {lock:?}"
            );
        },
        port,
    )
    .await;

    Ok(())
}

/// A relock of every component regenerates each lock. A deploy that kept its editor's stale
/// lock still records the imports' current lock hashes, so the skip check would keep it.
#[sqlx::test(fixtures("base"))]
async fn app_relock_of_every_component_regenerates_a_kept_stale_lock(
    db: Pool<Postgres>,
) -> anyhow::Result<()> {
    std::env::set_var("DEPENDENCY_JOB_DEBOUNCE_DELAY", "0");
    let (client, port, _s) = init_client(db.clone()).await;
    let mut completed = listen_for_completed_jobs(&db).await;
    let published = plant_raw_app(&db).await?;

    in_test_worker(
        &db,
        async {
            client
                .create_script(W, &py_script("f/rel/a", A_WITH_TINY, None))
                .await
                .unwrap();
            wait_for_jobs(&db, &mut completed, 1).await;

            // The stale lock a deploy kept, under the hashes it recorded.
            sqlx::query(
                "UPDATE app_version SET value = jsonb_set(value::jsonb,
                 '{runnables,a,inlineScript,lock}', '\"# py: 3.12\\n\"')::json WHERE id = $1",
            )
            .bind(published)
            .execute(&db)
            .await
            .unwrap();

            let every = windmill_dep_map::trigger_dependents::RELOCK_ALL_APP_COMPONENTS;
            push_app_dependency_job(&db, published, Some(&[every])).await;
            wait_for_jobs(&db, &mut completed, 1).await;

            let lock = app_lock(&db, published).await;
            assert!(
                lock.as_deref().unwrap_or("").contains("tiny"),
                "the kept stale lock is regenerated: {lock:?}"
            );
        },
        port,
    )
    .await;

    Ok(())
}

/// `app_version.id` is one sequence for the whole instance and an imported job row carries the
/// `runnable_id` it was given, so a dependency job relocks only a version of its own workspace.
#[sqlx::test(fixtures("base"))]
async fn app_dependency_job_leaves_a_version_of_another_workspace_alone(
    db: Pool<Postgres>,
) -> anyhow::Result<()> {
    let (_client, port, _s) = init_client(db.clone()).await;
    let mut completed = listen_for_completed_jobs(&db).await;

    sqlx::query("INSERT INTO workspace (id, name, owner) VALUES ('other', 'other', 'test-user')")
        .execute(&db)
        .await?;
    let app_id: i64 = sqlx::query_scalar(
        "INSERT INTO app (workspace_id, path, summary, policy, versions, extra_perms)
         VALUES ('other', 'f/rel/app', '', '{}'::jsonb, '{}', '{}'::jsonb) RETURNING id",
    )
    .fetch_one(&db)
    .await?;
    let foreign: i64 = sqlx::query_scalar(
        "INSERT INTO app_version (app_id, value, created_by, raw_app)
         VALUES ($1, $2, 'test-user', true) RETURNING id",
    )
    .bind(app_id)
    .bind(
        serde_json::json!({ "runnables": { "a": { "type": "inline", "inlineScript": {
            "content": A, "language": "python3"
        }}}}),
    )
    .fetch_one(&db)
    .await?;

    in_test_worker(
        &db,
        async {
            push_app_dependency_job(&db, foreign, None).await;
            wait_for_jobs(&db, &mut completed, 1).await;
            assert_eq!(app_lock(&db, foreign).await, None);
        },
        port,
    )
    .await;

    Ok(())
}
