use serde::de::DeserializeOwned;
use serial_test::serial;

#[cfg(feature = "enterprise")]
use chrono::Timelike;

use serde::Deserialize;
use serde_json::json;
use sqlx::{types::Uuid, Pool, Postgres};

#[cfg(feature = "enterprise")]
use tokio::time::{timeout, Duration};

#[cfg(feature = "python")]
use windmill_api_client::types::{CreateFlowBody, RawScript};
#[cfg(feature = "enterprise")]
use windmill_api_client::types::{EditSchedule, NewSchedule, ScriptArgs};

#[cfg(feature = "deno_core")]
use windmill_common::flows::InputTransform;

#[cfg(any(feature = "python", feature = "deno_core"))]
use windmill_common::flow_status::RestartedFrom;
use windmill_common::{
    flows::FlowValue,
    jobs::{JobPayload, RawCode},
    scripts::ScriptLang,
};
use windmill_test_utils::*;

#[cfg(feature = "enterprise")]
use futures::StreamExt;
use windmill_common::flows::FlowModule;
use windmill_common::flows::FlowModuleValue;

// async fn _print_job(id: Uuid, db: &Pool<Postgres>) -> Result<(), anyhow::Error> {
//     tracing::info!(
//         "{:#?}",
//         get_job_by_id(db.begin().await?, "test-workspace", id)
//             .await?
//             .0
//     );
//     Ok(())
// }

#[cfg(feature = "deno_core")]
#[sqlx::test(fixtures("base"))]
async fn test_iteration(db: Pool<Postgres>) -> anyhow::Result<()> {
    initialize_tracing().await;

    let server = ApiServer::start(db.clone()).await?;

    let flow: FlowValue = serde_json::from_value(serde_json::json!({
        "modules": [{
            "value": {
                "type": "forloopflow",
                "iterator": { "type": "javascript", "expr": "result.items" },
                "skip_failures": false,
                "modules": [{
                    "value": {
                        "input_transforms": {
                            "n": {
                                "type": "javascript",
                                "expr": "flow_input.iter.value",
                            },
                        },
                        "type": "rawscript",
                        "language": "python3",
                        "content": "def main(n):\n    if 1 < n:\n        raise StopIteration(n)",
                    },
                }],
            },
        }],
    }))
    .unwrap();

    let result =
        RunJob::from(JobPayload::RawFlow { value: flow.clone(), path: None, restarted_from: None })
            .arg("items", json!([]))
            .run_until_complete(&db, false, server.addr.port())
            .await
            .json_result()
            .unwrap();
    assert_eq!(result, serde_json::json!([]));

    /* Don't actually test that this does 257 jobs or that will take forever. */
    let result =
        RunJob::from(JobPayload::RawFlow { value: flow.clone(), path: None, restarted_from: None })
            .arg("items", json!((0..257).collect::<Vec<_>>()))
            .run_until_complete(&db, false, server.addr.port())
            .await
            .json_result()
            .unwrap();
    assert!(matches!(result, serde_json::Value::Array(_)));
    assert!(result[2]["error"]
        .as_object()
        .unwrap()
        .get("message")
        .unwrap()
        .as_str()
        .unwrap()
        .contains("2"));
    Ok(())
}

#[cfg(feature = "deno_core")]
#[sqlx::test(fixtures("base"))]
async fn test_iteration_parallel(db: Pool<Postgres>) -> anyhow::Result<()> {
    initialize_tracing().await;

    let server = ApiServer::start(db.clone()).await?;

    let flow: FlowValue = serde_json::from_value(serde_json::json!({
        "modules": [{
            "value": {
                "type": "forloopflow",
                "iterator": { "type": "javascript", "expr": "result.items" },
                "skip_failures": false,
                "parallel": true,
                "modules": [{
                    "value": {
                        "input_transforms": {
                            "n": {
                                "type": "javascript",
                                "expr": "flow_input.iter.value",
                            },
                        },
                        "type": "rawscript",
                        "language": "python3",
                        "content": "def main(n):\n    if 1 < n:\n        raise StopIteration(n)",
                    },
                }],
            },
        }],
    }))
    .unwrap();

    let result =
        RunJob::from(JobPayload::RawFlow { value: flow.clone(), path: None, restarted_from: None })
            .arg("items", json!([]))
            .run_until_complete(&db, false, server.addr.port())
            .await
            .json_result()
            .unwrap();
    assert_eq!(result, serde_json::json!([]));

    /* Don't actually test that this does 257 jobs or that will take forever. */
    let job =
        RunJob::from(JobPayload::RawFlow { value: flow.clone(), path: None, restarted_from: None })
            .arg("items", json!((0..50).collect::<Vec<_>>()))
            .run_until_complete(&db, false, server.addr.port())
            .await;
    // println!("{:#?}", job);
    let result = job.json_result().unwrap();
    assert!(matches!(result, serde_json::Value::Array(_)));
    assert!(result[2]["error"]
        .as_object()
        .unwrap()
        .get("message")
        .unwrap()
        .as_str()
        .unwrap()
        .contains("2"));
    Ok(())
}

#[cfg(feature = "deno_core")]
#[sqlx::test(fixtures("base"))]
async fn test_iteration_labels(db: Pool<Postgres>) -> anyhow::Result<()> {
    initialize_tracing().await;

    let server = ApiServer::start(db.clone()).await?;

    let label_loop = |id: &str, parallel: bool, label: &str| {
        json!({
            "id": id,
            "value": {
                "type": "forloopflow",
                "iterator": { "type": "javascript", "expr": "flow_input.items" },
                "skip_failures": false,
                "parallel": parallel,
                "iteration_label": { "type": "javascript", "expr": label },
                "modules": [
                    { "id": format!("{id}_a"), "value": { "type": "identity" } },
                    { "id": format!("{id}_b"), "value": { "type": "identity" } },
                ],
            },
        })
    };
    let flow: FlowValue = serde_json::from_value(json!({
        "modules": [
            label_loop("seq", false, "flow_input.iter.value.name"),
            label_loop("par", true, "`${flow_input.iter.index}:${flow_input.iter.value.name}`"),
            label_loop("bad", false, "flow_input.iter.value.missing.name"),
        ],
    }))
    .unwrap();

    let job = RunJob::from(JobPayload::RawFlow { value: flow, path: None, restarted_from: None })
        .arg(
            "items",
            json!([{ "name": "acme" }, { "name": null }, { "name": "globex" }]),
        )
        .run_until_complete(&db, false, server.addr.port())
        .await;
    assert!(job.success, "{:?}", job.json_result());

    let labels = |id: &str| get_module(&job, id).and_then(|m| m.flow_jobs_labels());
    assert_eq!(
        labels("seq"),
        Some(vec![
            Some("acme".to_string()),
            None,
            Some("globex".to_string())
        ])
    );
    assert_eq!(
        labels("par"),
        Some(vec![
            Some("0:acme".to_string()),
            Some("1:null".to_string()),
            Some("2:globex".to_string())
        ])
    );
    // A label that fails to evaluate leaves the iteration unlabelled and the loop running.
    assert_eq!(labels("bad"), Some(vec![None, None, None]));
    Ok(())
}

#[cfg(feature = "deno_core")]
#[sqlx::test(fixtures("base"))]
async fn test_bun_flow(db: Pool<Postgres>) -> anyhow::Result<()> {
    initialize_tracing().await;

    let server = ApiServer::start(db.clone()).await?;

    let numbers = "export function main() { return [1, 2, 3]; }";
    let doubles = "export function main(n) { return n * 2; }";

    let flow = {
        use windmill_common::flows::{FlowModule, FlowModuleValue};

        FlowValue {
            modules: vec![
                FlowModule {
                    id: "a".to_string(),
                    value: FlowModuleValue::RawScript {
                        input_transforms: Default::default(),
                        language: ScriptLang::Bun,
                        content: numbers.to_string(),
                        path: None,
                        lock: None,
                        tag: None,
                        concurrency_settings: windmill_common::runnable_settings::ConcurrencySettings::default()
                            .into(),
                        is_trigger: None,
                        assets: None,
                    }
                    .into(),
                    stop_after_if: Default::default(),
                    stop_after_all_iters_if: Default::default(),
                    summary: Default::default(),
                    suspend: Default::default(),
                    retry: None,
                    sleep: None,
                    cache_ttl: None,
                    cache_ignore_s3_path: None,
                    mock: None,
                    timeout: None,
                    priority: None,
                    delete_after_use: None,
                    delete_after_secs: None,
                    continue_on_error: None,
                    skip_if: None,
                    apply_preprocessor: None,
                    pass_flow_input_directly: None,
                    debouncing: None,
                    job_token_scopes: None,
                },
                FlowModule {
                    id: "b".to_string(),
                    value: FlowModuleValue::ForloopFlow {
                        iterator: InputTransform::Javascript { expr: "result".to_string() },
                        skip_failures: false,
                        parallel: false,
                        squash: None,
                        iteration_label: None,
                        failure_threshold: None,
                        parallelism: None,
                        modules: vec![FlowModule {
                            id: "c".to_string(),
                            value: FlowModuleValue::RawScript {
                                input_transforms: [(
                                    "n".to_string(),
                                    InputTransform::Javascript {
                                        expr: "flow_input.iter.value".to_string(),
                                    },
                                )]
                                .into(),
                                language: ScriptLang::Bun,
                                content: doubles.to_string(),
                                path: None,
                                lock: None,
                                tag: None,
                                concurrency_settings:
                                    windmill_common::runnable_settings::ConcurrencySettings::default().into(),
                                is_trigger: None,
                                assets: None,
                            }
                            .into(),
                            stop_after_if: Default::default(),
                            stop_after_all_iters_if: Default::default(),
                            summary: Default::default(),
                            suspend: Default::default(),
                            retry: None,
                            sleep: None,
                            cache_ttl: None,
                            cache_ignore_s3_path: None,
                            mock: None,
                            timeout: None,
                            priority: None,
                            delete_after_use: None,
                    delete_after_secs: None,
                            continue_on_error: None,
                            skip_if: None,
                            apply_preprocessor: None,
                            pass_flow_input_directly: None,
                            debouncing: None,
                            job_token_scopes: None,
                        }],
                        modules_node: None,
                    }
                    .into(),
                    stop_after_if: Default::default(),
                    stop_after_all_iters_if: Default::default(),
                    summary: Default::default(),
                    suspend: Default::default(),
                    retry: None,
                    sleep: None,
                    cache_ttl: None,
                    cache_ignore_s3_path: None,
                    mock: None,
                    timeout: None,
                    priority: None,
                    delete_after_use: None,
                    delete_after_secs: None,
                    continue_on_error: None,
                    skip_if: None,
                    apply_preprocessor: None,
                    pass_flow_input_directly: None,
                    debouncing: None,
                    job_token_scopes: None,
                },
            ],
            same_worker: false,
            ..Default::default()
        }
    };

    let job = JobPayload::RawFlow { value: flow, path: None, restarted_from: None };
    let port = server.addr.port();

    for i in 0..50 {
        println!("bun flow iteration: {}", i);
        let job = run_job_in_new_worker_until_complete(&db, false, job.clone(), port).await;
        // println!("job: {:#?}", job.flow_status);
        let result = job.json_result().unwrap();
        assert_eq!(result, serde_json::json!([2, 4, 6]), "iteration: {}", i);
    }
    Ok(())
}

#[sqlx::test(fixtures("base"))]
async fn test_flow_timeout_runs_failure_module(db: Pool<Postgres>) -> anyhow::Result<()> {
    initialize_tracing().await;
    let server = ApiServer::start(db.clone()).await?;

    // Parked at an approval past its timeout, the flow holds no worker: only the sweep ends it.
    let flow: FlowValue = serde_json::from_value(json!({
        "timeout": 1,
        "modules": [
            {"id": "a", "value": {"type": "identity"},
             "suspend": {"required_events": 1, "timeout": 600, "continue_on_disapprove_timeout": true}},
            {"id": "b", "value": {"type": "identity"}},
        ],
        "failure_module": {"id": "failure", "value": {"type": "identity"}},
    }))
    .unwrap();

    let sweep_db = db.clone();
    let job = RunJob::from(JobPayload::RawFlow { value: flow, path: None, restarted_from: None })
        .run_until_complete_with(&db, false, server.addr.port(), |id| {
            sweep_while_suspended(sweep_db.clone(), id)
        })
        .await;

    assert_eq!(job.canceled_by.as_deref(), Some("timeout"));
    let ran: Vec<(String, serde_json::Value)> = sqlx::query_as(
        "SELECT j.flow_step_id, c.result FROM v2_job j JOIN v2_job_completed c USING (id)
         WHERE j.parent_job = $1 ORDER BY j.created_at",
    )
    .bind(job.id)
    .fetch_all(&db)
    .await?;
    assert_eq!(
        ran.iter().map(|(s, _)| s.as_str()).collect::<Vec<_>>(),
        vec!["a", "failure"]
    );
    assert_eq!(
        ran[1].1["error"]["message"],
        json!("flow terminated due to timeout: the flow exceeded its 1s timeout")
    );
    Ok(())
}

/// A subflow can be the failure module: it gets the error, it is recorded on the flow's status, and
/// its own early stop (here also a skip) leaves the flow failed rather than skipped.
#[cfg(feature = "quickjs")]
#[sqlx::test(fixtures("base"))]
async fn test_subflow_failure_module(db: Pool<Postgres>) -> anyhow::Result<()> {
    initialize_tracing().await;
    let server = ApiServer::start(db.clone()).await?;

    // Version ids no other test uses: the flow cache is per process and keyed by version id.
    let deploy = |version: i64, path: &'static str, value: serde_json::Value| {
        sqlx::query(
            "WITH v AS (
                 INSERT INTO flow_version (id, workspace_id, path, schema, value, created_by)
                 VALUES ($1, 'test-workspace', $2, '{}'::jsonb, $3, 'system'))
             INSERT INTO flow (workspace_id, summary, description, path, versions, schema, value, edited_by)
             VALUES ('test-workspace', '', '', $2, ARRAY[$1]::bigint[], '{}'::jsonb, $3, 'system')",
        )
        .bind(version)
        .bind(path)
        .bind(value)
        .execute(&db)
    };
    let run = |flow: serde_json::Value| {
        let value: FlowValue = serde_json::from_value(flow).unwrap();
        RunJob::from(JobPayload::RawFlow { value, path: None, restarted_from: None })
            .run_until_complete(&db, false, server.addr.port())
    };

    deploy(
        2932001,
        "f/system/on_error",
        json!({ "modules": [
            {"id": "h", "value": {"type": "identity"},
             "stop_after_if": {"expr": "true", "skip_if_stopped": true}},
            {"id": "i", "value": {"type": "identity"}},
        ]}),
    )
    .await?;

    let job = run(json!({
        "modules": [{"id": "a", "value": {
            "type": "rawscript", "language": "bash", "content": "exit 3", "input_transforms": {},
        }}],
        "failure_module": {"id": "failure", "value": {
            "type": "flow", "path": "f/system/on_error",
            "input_transforms": {"error": {"type": "javascript", "expr": "error"}},
        }},
    }))
    .await;

    let (status, module, step_id): (String, serde_json::Value, serde_json::Value) = sqlx::query_as(
        "SELECT status::text, flow_status->'failure_module', result->'error'->'step_id'
         FROM v2_job_completed WHERE id = $1",
    )
    .bind(job.id)
    .fetch_one(&db)
    .await?;
    assert_eq!(status, "failure");
    assert_eq!(module["type"], "Success");
    assert_eq!(module["parent_module"], "a");
    assert_eq!(step_id, "a", "the subflow is given the step's error");

    // A handler that fails and recovers its own failure did not recover the step it handles, here
    // in a loop, whose iteration reports to the root.
    let failing_step = json!({"id": "a", "value": {
        "type": "rawscript", "language": "bash", "content": "exit 3", "input_transforms": {},
    }});
    deploy(
        2932002,
        "f/system/on_error_recovered",
        json!({
            "modules": [failing_step],
            "failure_module": {"id": "failure", "value": {
                "type": "rawscript", "language": "bash", "input_transforms": {},
                "content": "echo '{\"recover\": true}' > result.json",
            }},
        }),
    )
    .await?;
    let job = run(json!({
        "modules": [{"id": "l", "value": {
            "type": "forloopflow", "skip_failures": false,
            "iterator": {"type": "static", "value": [1]}, "modules": [failing_step],
        }}],
        "failure_module": {"id": "failure", "value": {
            "type": "flow", "path": "f/system/on_error_recovered", "input_transforms": {},
        }},
    }))
    .await;
    assert!(!job.success);
    assert_eq!(job.json_result(), Some(json!([{ "recover": true }])));
    Ok(())
}

#[sqlx::test(fixtures("base"))]
async fn test_subflow_timeout_fails_the_calling_step(db: Pool<Postgres>) -> anyhow::Result<()> {
    initialize_tracing().await;
    let server = ApiServer::start(db.clone()).await?;

    // A subflow's own 1s holds when it runs as a step. Its expiry is a failed step to the caller,
    // which goes on, not a cancel of the caller, and the caller sees the timeout error whether or
    // not the subflow has a failure module.
    // Version ids no other test uses: the flow cache is per process and keyed by version id.
    let deploy = |path: &'static str, version: i64, value: serde_json::Value| {
        let db = db.clone();
        async move {
            sqlx::query(
                "INSERT INTO flow (workspace_id, summary, description, path, versions, schema, value, edited_by)
                 VALUES ('test-workspace', '', '', $1, ARRAY[$2]::bigint[], '{}'::jsonb, $3, 'system')",
            )
            .bind(path)
            .bind(version)
            .bind(&value)
            .execute(&db)
            .await?;
            sqlx::query(
                "INSERT INTO flow_version (id, workspace_id, path, schema, value, created_by)
                 VALUES ($1, 'test-workspace', $2, '{}'::jsonb, $3, 'system')",
            )
            .bind(version)
            .bind(path)
            .bind(&value)
            .execute(&db)
            .await?;
            anyhow::Ok(())
        }
    };
    let parked = json!([
        {"id": "a", "value": {"type": "identity"},
         "suspend": {"required_events": 1, "timeout": 600}},
        {"id": "b", "value": {"type": "identity"}},
    ]);
    deploy(
        "f/system/handled",
        417001,
        json!({"timeout": 1, "modules": parked,
               "failure_module": {"id": "failure", "value": {"type": "identity"}}}),
    )
    .await?;
    deploy(
        "f/system/bare",
        417002,
        json!({"timeout": 1, "modules": parked}),
    )
    .await?;
    let call = |id: &str, path: &str| {
        json!({"id": id, "continue_on_error": true,
               "value": {"type": "flow", "path": path, "input_transforms": {}}})
    };
    // An identity step returns its input: the error its caller saw from the step before.
    let seen = |id: &str| json!({"id": id, "value": {"type": "identity"}});
    let flow: FlowValue = serde_json::from_value(json!({
        "modules": [
            call("handled", "f/system/handled"), seen("seen_handled"),
            call("bare", "f/system/bare"), seen("seen_bare"),
        ],
    }))
    .unwrap();

    let sweep_db = db.clone();
    let job = RunJob::from(JobPayload::RawFlow { value: flow, path: None, restarted_from: None })
        .run_until_complete_with(&db, false, server.addr.port(), |id| {
            sweep_while_suspended(sweep_db.clone(), id)
        })
        .await;

    assert!(
        job.success,
        "the caller must go on: {:?}",
        job.json_result()
    );
    assert_eq!(job.canceled_by, None);
    let steps: Vec<(String, Option<String>, serde_json::Value)> = sqlx::query_as(
        "SELECT j.flow_step_id, c.canceled_by, c.result FROM v2_job j JOIN v2_job_completed c USING (id)
         WHERE j.parent_job = $1 ORDER BY j.created_at",
    )
    .bind(job.id)
    .fetch_all(&db)
    .await?;
    let timed_out = json!({"name": "ExecutionErr",
        "message": "flow terminated due to timeout: the flow exceeded its 1s timeout"});
    for (i, step) in ["handled", "bare"].iter().enumerate() {
        assert_eq!(steps[2 * i].0, *step);
        assert_eq!(steps[2 * i].1.as_deref(), Some("timeout"));
        assert_eq!(steps[2 * i + 1].2["error"], timed_out, "seen after {step}");
    }
    let sub_steps: Vec<String> = sqlx::query_scalar(
        "SELECT flow_step_id FROM v2_job WHERE parent_job =
           (SELECT id FROM v2_job WHERE parent_job = $1 AND flow_step_id = 'handled')
         ORDER BY created_at",
    )
    .bind(job.id)
    .fetch_all(&db)
    .await?;
    assert_eq!(sub_steps, vec!["a", "failure"]);
    Ok(())
}

/// Runs the timeout sweep each time a flow of `root`'s tree is parked at an approval, a second
/// later so its 1s timeout has passed: parked, it holds no worker and only the sweep ends it.
async fn sweep_while_suspended(db: Pool<Postgres>, root: uuid::Uuid) {
    tokio::spawn(async move {
        loop {
            tokio::time::sleep(std::time::Duration::from_millis(500)).await;
            let (running, suspended): (bool, bool) = sqlx::query_as(
                "SELECT EXISTS (SELECT 1 FROM v2_job_queue WHERE id = $1),
                        EXISTS (SELECT 1 FROM v2_job_queue q JOIN v2_job j USING (id)
                                WHERE (j.id = $1 OR j.parent_job = $1) AND q.suspend > 0)",
            )
            .bind(root)
            .fetch_one(&db)
            .await
            .unwrap();
            if !running {
                break;
            }
            if suspended {
                tokio::time::sleep(std::time::Duration::from_secs(1)).await;
                windmill_queue::cancel_timed_out_flows(&db).await.unwrap();
            }
        }
    });
}

#[cfg(feature = "python")]
#[sqlx::test(fixtures("base"))]
async fn test_identity(db: Pool<Postgres>) -> anyhow::Result<()> {
    initialize_tracing().await;

    let server = ApiServer::start(db.clone()).await?;

    let flow: FlowValue = serde_json::from_value(serde_json::json!({
        "modules": [{
                "value": {
                    "type": "rawscript",
                    "language": "python3",
                    "content": "def main(): return 42",
                }}, {
                    "value": {
                        "type": "identity",
                    },
                }, {
                    "value": {
                        "type": "identity",
                    },
                }, {
                    "value": {
                        "type": "identity",
                    },
                }],
    }))
    .unwrap();

    let result =
        RunJob::from(JobPayload::RawFlow { value: flow.clone(), path: None, restarted_from: None })
            .run_until_complete(&db, false, server.addr.port())
            .await
            .json_result()
            .unwrap();
    assert_eq!(result, serde_json::json!(42));
    Ok(())
}

#[cfg(feature = "deno_core")]
#[sqlx::test(fixtures("base"))]
async fn test_bun_flow_same_worker(db: Pool<Postgres>) -> anyhow::Result<()> {
    initialize_tracing().await;

    let server = ApiServer::start(db.clone()).await?;

    let write_file = r#"export async function main(loop: boolean, i: number, path: string) {
            await Bun.write(`./shared/${path}`, `${loop} ${i}`);
        }"#
    .to_string();

    let flow = FlowValue {
            modules: vec![
                FlowModule {
                    id: "a".to_string(),
                    value: FlowModuleValue::RawScript {
                        input_transforms: [
                            (
                                "loop".to_string(),
                                InputTransform::Static { value: windmill_common::worker::to_raw_value(&false) },
                            ),
                            ("i".to_string(), InputTransform::Static { value: windmill_common::worker::to_raw_value(&1) }),
                            (
                                "path".to_string(),
                                InputTransform::Static { value: windmill_common::worker::to_raw_value(&"outer.txt") },
                            ),
                        ]
                        .into(),
                        language: ScriptLang::Bun,
                        content: write_file.clone(),
                        path: None,
                        lock: None,
                        tag: None,
                        concurrency_settings: windmill_common::runnable_settings::ConcurrencySettings::default().into(),
                        is_trigger: None,
                        assets: None,

                    }.into(),
                    stop_after_if: Default::default(),
                    stop_after_all_iters_if: Default::default(),
                    summary: Default::default(),
                    suspend: Default::default(),
                    retry: None,
                    sleep: None,
                    cache_ttl: None,
                    cache_ignore_s3_path: None,
                    mock: None,
                    timeout: None,
                    priority: None,
                    delete_after_use: None,
                    delete_after_secs: None,
                    continue_on_error: None,
                    skip_if: None,
                    apply_preprocessor: None,
                    pass_flow_input_directly: None,
                    debouncing: None,
                    job_token_scopes: None,
                },
                FlowModule {
                    id: "b".to_string(),
                    value: FlowModuleValue::ForloopFlow {
                        iterator: InputTransform::Static { value: windmill_common::worker::to_raw_value(&[1, 2, 3]) },
                        skip_failures: false,
                        parallel: false,
                        squash: None,
                        iteration_label: None,
                        failure_threshold: None,
                        parallelism: None,
                        modules: vec![
                            FlowModule {
                                id: "d".to_string(),
                                value: FlowModuleValue::RawScript {
                                    input_transforms: [
                                        (
                                            "i".to_string(),
                                            InputTransform::Javascript {
                                                expr: "flow_input.iter.value".to_string(),
                                            },
                                        ),
                                        (
                                            "loop".to_string(),
                                            InputTransform::Static { value: windmill_common::worker::to_raw_value(&true) },
                                        ),
                                        (
                                            "path".to_string(),
                                            InputTransform::Static { value: windmill_common::worker::to_raw_value(&"inner.txt") },
                                        ),
                                    ]
                                    .into(),
                                    language: ScriptLang::Bun,
                                    content: write_file,
                                    path: None,
                                    lock: None,
                                    tag: None,
                                    concurrency_settings: windmill_common::runnable_settings::ConcurrencySettings::default().into(),
                                    is_trigger: None,
                                    assets: None,
                                }.into(),
                                stop_after_if: Default::default(),
                                stop_after_all_iters_if: Default::default(),
                                summary: Default::default(),
                                suspend: Default::default(),
                                retry: None,
                                sleep: None,
                                cache_ttl: None,
                                cache_ignore_s3_path: None,
                                mock: None,
                                timeout: None,
                                priority: None,
                                delete_after_use: None,
                    delete_after_secs: None,
                                continue_on_error: None,
                                skip_if: None,
                                apply_preprocessor: None,
                                pass_flow_input_directly: None,
                                debouncing: None,
                                job_token_scopes: None,
                            },
                            FlowModule {
                                id: "e".to_string(),
                                value: FlowModuleValue::RawScript {
                                    input_transforms: [(
                                        "path".to_string(),
                                        InputTransform::Static { value: windmill_common::worker::to_raw_value(&"inner.txt") },
                                    ), (
                                        "path2".to_string(),
                                        InputTransform::Static { value: windmill_common::worker::to_raw_value(&"outer.txt") },
                                    )]
                                    .into(),
                                    language: ScriptLang::Bun,
                                    content: r#"export async function main(path: string, path2: string) {
                                        return await Bun.file(`./shared/${path}`).text() + "," + await Bun.file(`./shared/${path2}`).text();
                                    }"#
                                    .to_string(),
                                    path: None,
                                    lock: None,
                                    tag: None,
                                    concurrency_settings: windmill_common::runnable_settings::ConcurrencySettings::default().into(),
                                    is_trigger: None,
                                    assets: None,

                                }.into(),
                                stop_after_if: Default::default(),
                                stop_after_all_iters_if: Default::default(),
                                summary: Default::default(),
                                suspend: Default::default(),
                                retry: None,
                                sleep: None,
                                cache_ttl: None,
                                cache_ignore_s3_path: None,
                                mock: None,
                                timeout: None,
                                priority: None,
                                delete_after_use: None,
                    delete_after_secs: None,
                                continue_on_error: None,
                                skip_if: None,
                                apply_preprocessor: None,
                                pass_flow_input_directly: None,
                                debouncing: None,
                                job_token_scopes: None,
                            },
                        ],
                        modules_node: None,
                    }.into(),
                    stop_after_if: Default::default(),
                    stop_after_all_iters_if: Default::default(),
                    summary: Default::default(),
                    suspend: Default::default(),
                    retry: None,
                    sleep: None,
                    cache_ttl: None,
                    cache_ignore_s3_path: None,
                    mock: None,
                    timeout: None,
                    priority: None,
                    delete_after_use: None,
                    delete_after_secs: None,
                    continue_on_error: None,
                    skip_if: None,
                    apply_preprocessor: None,
                    pass_flow_input_directly: None,
                    debouncing: None,
                    job_token_scopes: None,
                },
                FlowModule {
                    id: "c".to_string(),
                    value: FlowModuleValue::RawScript {
                        input_transforms: [
                            (
                                "loops".to_string(),
                                InputTransform::Javascript { expr: "results.b".to_string() },
                            ),
                            (
                                "path".to_string(),
                                InputTransform::Static { value: windmill_common::worker::to_raw_value(&"outer.txt") },
                            ),
                            (
                                "path2".to_string(),
                                InputTransform::Static { value: windmill_common::worker::to_raw_value(&"inner.txt") },
                            ),
                        ]
                        .into(),
                        language: ScriptLang::Bun,
                        content: r#"export async function main(path: string, loops: string[], path2: string) {
                            return await Bun.file(`./shared/${path}`).text() + "," + loops + "," + await Bun.file(`./shared/${path2}`).text();
                        }"#
                        .to_string(),
                        path: None,
                        lock: None,
                        tag: None,
                        concurrency_settings: windmill_common::runnable_settings::ConcurrencySettings::default().into(),
                        is_trigger: None,
                        assets: None,
                    }.into(),
                    stop_after_if: Default::default(),
                    stop_after_all_iters_if: Default::default(),
                    summary: Default::default(),
                    suspend: Default::default(),
                    retry: None,
                    sleep: None,
                    cache_ttl: None,
                    cache_ignore_s3_path: None,
                    mock: None,
                    timeout: None,
                    priority: None,
                    delete_after_use: None,
                    delete_after_secs: None,
                    continue_on_error: None,
                    skip_if: None,
                    apply_preprocessor: None,
                    pass_flow_input_directly: None,
                    debouncing: None,
                    job_token_scopes: None,
                },
            ],
            same_worker: true,
            ..Default::default()
        };

    let job = JobPayload::RawFlow { value: flow, path: None, restarted_from: None };

    let result = run_job_in_new_worker_until_complete(&db, false, job.clone(), server.addr.port())
        .await
        .json_result()
        .unwrap();
    assert_eq!(
        result,
        serde_json::json!("false 1,true 1,false 1,true 2,false 1,true 3,false 1,true 3")
    );
    Ok(())
}

#[cfg(feature = "deno_core")]
#[sqlx::test(fixtures("base"))]
async fn test_same_worker_survives_empty_branch(db: Pool<Postgres>) -> anyhow::Result<()> {
    initialize_tracing().await;

    let server: ApiServer = ApiServer::start(db.clone()).await?;

    // No branch matches and the default is empty, so `a` completes without spawning a job and
    // hands the flow back over the UpdateFlow channel. `b` must still be pinned to the worker.
    let flow: FlowValue = serde_json::from_value(json!({
        "same_worker": true,
        "modules": [
            {
                "id": "a",
                "value": {
                    "type": "branchone",
                    "branches": [{
                        "expr": "false",
                        "modules": [{
                            "id": "c",
                            "value": {
                                "type": "rawscript",
                                "language": "bun",
                                "content": "export function main(){ return 1 }",
                            }
                        }]
                    }],
                    "default": []
                }
            },
            {
                "id": "b",
                "value": {
                    "type": "rawscript",
                    "language": "bun",
                    "content": "export function main(){ return 42 }",
                }
            }
        ]
    }))
    .unwrap();

    let job = run_job_in_new_worker_until_complete(
        &db,
        false,
        JobPayload::RawFlow { value: flow, path: None, restarted_from: None },
        server.addr.port(),
    )
    .await;
    assert_eq!(job.json_result().unwrap(), json!(42));

    let same_worker: Option<bool> = sqlx::query_scalar(
        "SELECT same_worker FROM v2_job WHERE parent_job = $1 AND flow_step_id = 'b'",
    )
    .bind(job.id)
    .fetch_one(&db)
    .await?;
    assert_eq!(same_worker, Some(true));

    Ok(())
}

#[sqlx::test(fixtures("base"))]
async fn test_flow_result_by_id(db: Pool<Postgres>) -> anyhow::Result<()> {
    initialize_tracing().await;

    let server: ApiServer = ApiServer::start(db.clone()).await?;
    let port = server.addr.port();

    let flow: FlowValue = serde_json::from_value(json!({
            "modules": [
                {
                    "id": "a",
                    "value": {
                        "type": "rawscript",
                        "language": "bun",
                        "content": "export function main(){ return 42 }",
                    }
                },
                {
                    "value": {
                        "branches": [
                            {
                                "modules": [{
                                    "value": {
                                        "branches": [{"modules": [                {
                                            "id": "d",
                                            "value": {
                                                "input_transforms": {"v": {"type": "javascript", "expr": "results.a"}},
                                                "type": "rawscript",
                                                "language": "bun",
                                                "content": "export function main(v){ return v }",
                                            }

                                        },]}],
                                        "type": "branchall",
                                    }
                                }],
                            }],
                            "type": "branchall",
                        },
                    }
            ],
        }))
        .unwrap();

    let job = JobPayload::RawFlow { value: flow, path: None, restarted_from: None };
    let result = run_job_in_new_worker_until_complete(&db, false, job.clone(), port)
        .await
        .json_result()
        .unwrap();
    assert_eq!(result, serde_json::json!([[42]]));
    Ok(())
}

#[cfg(feature = "deno_core")]
#[sqlx::test(fixtures("base"))]
async fn test_stop_after_if(db: Pool<Postgres>) -> anyhow::Result<()> {
    initialize_tracing().await;
    // let server = ApiServer::start(db.clone()).await?;
    // let port = server.addr.port();

    let port = 123;
    let flow: FlowValue = serde_json::from_value(serde_json::json!({
        "modules": [
            {
                "id": "a",
                "value": {
                    "input_transforms": { "n": { "type": "javascript", "expr": "flow_input.n" } },
                    "type": "rawscript",
                    "language": "python3",
                    "content": "def main(n): return n",
                },
                "stop_after_if": {
                    "expr": "result < 0",
                    "skip_if_stopped": false,
                },
            },
            {
                "id": "b",
                "value": {
                    "input_transforms": { "n": { "type": "javascript", "expr": "results.a" } },
                    "type": "rawscript",
                    "language": "python3",
                    "content": "def main(n): return f'last step saw {n}'",
                },
            },
        ],
    }))
    .unwrap();
    let job = JobPayload::RawFlow { value: flow, path: None, restarted_from: None };

    let result = RunJob::from(job.clone())
        .arg("n", json!(123))
        .run_until_complete(&db, false, port)
        .await
        .json_result()
        .unwrap();
    assert_eq!(json!("last step saw 123"), result);

    let cjob = RunJob::from(job.clone())
        .arg("n", json!(-123))
        .run_until_complete(&db, false, port)
        .await;

    let result = cjob.json_result().unwrap();
    assert_eq!(json!(-123), result);
    Ok(())
}

#[cfg(feature = "deno_core")]
#[sqlx::test(fixtures("base"))]
async fn test_stop_after_if_nested(db: Pool<Postgres>) -> anyhow::Result<()> {
    initialize_tracing().await;
    // let server = ApiServer::start(db.clone()).await?;
    // let port = server.addr.port();

    let port = 123;
    let flow: FlowValue = serde_json::from_value(serde_json::json!({
        "modules": [
            {
                "id": "a",
                "value": {
                    "branches": [{"modules": [{
                    "id": "b",
                    "value": {
                        "input_transforms": { "n": { "type": "javascript", "expr": "flow_input.n" } },
                        "type": "rawscript",
                        "language": "python3",
                        "content": "def main(n): return n",
                    },
                    "stop_after_if": {
                        "expr": "result < 0",
                        "skip_if_stopped": false,
                    }}]}],
                    "type": "branchall",
                    "parallel": false,
                },
            },
            {
                "id": "c",
                "value": {
                    "input_transforms": { "n": { "type": "javascript", "expr": "results.a" } },
                    "type": "rawscript",
                    "language": "python3",
                    "content": "def main(n): return f'last step saw {n}'",
                },
            },
        ],
    }))
    .unwrap();
    let job = JobPayload::RawFlow { value: flow, path: None, restarted_from: None };

    let result = RunJob::from(job.clone())
        .arg("n", json!(123))
        .run_until_complete(&db, false, port)
        .await
        .json_result()
        .unwrap();
    assert_eq!(json!("last step saw [123]"), result);

    let cjob = RunJob::from(job.clone())
        .arg("n", json!(-123))
        .run_until_complete(&db, false, port)
        .await;

    let result = cjob.json_result().unwrap();
    assert_eq!(json!([-123]), result);
    Ok(())
}

#[cfg(all(feature = "deno_core", feature = "python"))]
#[sqlx::test(fixtures("base"))]
async fn test_python_flow(db: Pool<Postgres>) -> anyhow::Result<()> {
    initialize_tracing().await;
    let server = ApiServer::start(db.clone()).await?;
    let port = server.addr.port();

    let numbers = "def main(): return [1, 2, 3]";
    let doubles = "def main(n): return n * 2";

    let flow: FlowValue = serde_json::from_value(serde_json::json!( {
        "modules": [
            {
                "value": {
                    "type": "rawscript",
                    "language": "python3",
                    "content": numbers,
                },
            },
            {
                "value": {
                    "type": "forloopflow",
                    "iterator": { "type": "javascript", "expr": "result" },
                    "skip_failures": false,
                    "modules": [{
                        "value": {
                            "input_transforms": {
                                "n": {
                                    "type": "javascript",
                                    "expr": "flow_input.iter.value",
                                },
                            },
                            "type": "rawscript",
                            "language": "python3",
                            "content": doubles,
                        },
                    }],
                },
            },
        ],
    }))
    .unwrap();

    for i in 0..10 {
        println!("python flow iteration: {}", i);
        let result = run_job_in_new_worker_until_complete(
            &db,
            false,
            JobPayload::RawFlow { value: flow.clone(), path: None, restarted_from: None },
            port,
        )
        .await
        .json_result()
        .unwrap();

        assert_eq!(result, serde_json::json!([2, 4, 6]), "iteration: {i}");
    }
    Ok(())
}

#[cfg(feature = "python")]
#[sqlx::test(fixtures("base"))]
async fn test_python_flow_2(db: Pool<Postgres>) -> anyhow::Result<()> {
    initialize_tracing().await;
    let server = ApiServer::start(db.clone()).await?;
    let port = server.addr.port();

    let flow: FlowValue = serde_json::from_value(serde_json::json!({
            "modules": [
                {
                    "value": {
                        "input_transforms": {},
                        "type": "rawscript",
                        "content": "import wmill\ndef main():  return \"Hello\"",
                        "language": "python3"
                    },
                }
            ]
    }))
    .unwrap();

    for i in 0..10 {
        println!("python flow iteration: {}", i);
        let result = run_job_in_new_worker_until_complete(
            &db,
            false,
            JobPayload::RawFlow { value: flow.clone(), path: None, restarted_from: None },
            port,
        )
        .await
        .json_result()
        .unwrap();

        assert_eq!(result, serde_json::json!("Hello"), "iteration: {i}");
    }
    Ok(())
}

#[sqlx::test(fixtures("base"))]
async fn test_go_job(db: Pool<Postgres>) -> anyhow::Result<()> {
    initialize_tracing().await;
    let server = ApiServer::start(db.clone()).await?;
    let port = server.addr.port();

    let content = r#"
package inner

import "fmt"

func main(derp string) (string, error) {
	fmt.Println("Hello, 世界")
	return fmt.Sprintf("hello %s", derp), nil
}
        "#
    .to_owned();

    let result = RunJob::from(JobPayload::Code(RawCode {
        hash: None,
        content,
        path: None,
        lock: None,
        language: ScriptLang::Go,
        cache_ttl: None,
        cache_ignore_s3_path: None,
        dedicated_worker: None,
        concurrency_settings: windmill_common::runnable_settings::ConcurrencySettings::default()
            .into(),
        debouncing_settings: windmill_common::runnable_settings::DebouncingSettings::default(),
        modules: None,
        tag: None,
    }))
    .arg("derp", json!("world"))
    .run_until_complete(&db, false, port)
    .await
    .json_result()
    .unwrap();

    assert_eq!(result, serde_json::json!("hello world"));
    Ok(())
}

#[cfg(feature = "rust")]
#[sqlx::test(fixtures("base"))]
async fn test_rust_job(db: Pool<Postgres>) -> anyhow::Result<()> {
    initialize_tracing().await;
    let server = ApiServer::start(db.clone()).await?;
    let port = server.addr.port();

    let content = r#"
fn main(world: String) -> Result<String, String> {
    println!("Which world to greet today?");
    Ok(format!("Hello {}!", world))
}
        "#
    .to_owned();

    let result = RunJob::from(JobPayload::Code(RawCode {
        hash: None,
        content,
        path: None,
        lock: None,
        language: ScriptLang::Rust,
        cache_ignore_s3_path: None,
        concurrency_settings: windmill_common::runnable_settings::ConcurrencySettings::default()
            .into(),
        debouncing_settings: windmill_common::runnable_settings::DebouncingSettings::default(),
        cache_ttl: None,
        dedicated_worker: None,
        modules: None,
        tag: None,
    }))
    .arg("world", json!("Hyrule"))
    .run_until_complete(&db, false, port)
    .await
    .json_result()
    .unwrap();

    assert_eq!(result, serde_json::json!("Hello Hyrule!"));
    Ok(())
}

/// The C# tests share the worker's C# cache as `DOTNET_CLI_HOME`, and .NET's first-run setup
/// there is not safe to run twice at once: on a fresh machine one of two concurrent first
/// builds can crash in it.
#[cfg(feature = "csharp")]
static CSHARP_FIRST_RUN: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

#[cfg(feature = "csharp")]
#[sqlx::test(fixtures("base"))]
async fn test_csharp_job(db: Pool<Postgres>) -> anyhow::Result<()> {
    let _first_run = CSHARP_FIRST_RUN.lock().await;
    initialize_tracing().await;
    let server = ApiServer::start(db.clone()).await?;
    let port = server.addr.port();

    let content = r#"
using System;

class Script
{
    public static string Main(string world, int b = 2)
    {
        Console.WriteLine($"Hello {world} - {b}. This is a log line");
        return $"Hello {world} - {b}";
    }
}
        "#
    .to_owned();

    let result = RunJob::from(JobPayload::Code(RawCode {
        hash: None,
        content,
        path: None,
        lock: None,
        language: ScriptLang::CSharp,
        cache_ttl: None,
        cache_ignore_s3_path: None,
        dedicated_worker: None,
        concurrency_settings: windmill_common::runnable_settings::ConcurrencySettings::default()
            .into(),
        debouncing_settings: windmill_common::runnable_settings::DebouncingSettings::default(),
        modules: None,
        tag: None,
    }))
    .arg("world", json!("Arakis"))
    .arg("b", json!(3))
    .run_until_complete(&db, false, port)
    .await
    .json_result()
    .unwrap();

    assert_eq!(result, serde_json::json!("Hello Arakis - 3"));
    Ok(())
}

#[cfg(feature = "csharp")]
#[sqlx::test(fixtures("base"))]
async fn test_csharp_job_omitted_args_take_declared_defaults(
    db: Pool<Postgres>,
) -> anyhow::Result<()> {
    let _first_run = CSHARP_FIRST_RUN.lock().await;
    initialize_tracing().await;
    let server = ApiServer::start(db.clone()).await?;
    let port = server.addr.port();

    let job = || {
        RunJob::from(JobPayload::Code(RawCode {
            hash: None,
            content: r#"
class Script
{
    const int Answer = 42;
    // `params` is not in the parsed signature, so the wrapper never passes it.
    public static string Main(string s = "World", int n = Answer, string @class = "c", params string[] rest)
    {
        return $"{s ?? "<null>"} {n} {@class} {rest.Length}";
    }
}
"#
            .to_owned(),
            path: None,
            lock: None,
            language: ScriptLang::CSharp,
            cache_ttl: None,
            cache_ignore_s3_path: None,
            dedicated_worker: None,
            concurrency_settings: windmill_common::runnable_settings::ConcurrencySettings::default(
            )
            .into(),
            debouncing_settings: windmill_common::runnable_settings::DebouncingSettings::default(),
            modules: None,
            tag: None,
        }))
    };

    let omitted = job()
        .run_until_complete(&db, false, port)
        .await
        .json_result()
        .unwrap();
    assert_eq!(omitted, json!("World 42 c 0"));

    let explicit = job()
        .arg("s", json!(null))
        .arg("n", json!(1))
        .arg("@class", json!("k"))
        .run_until_complete(&db, false, port)
        .await
        .json_result()
        .unwrap();
    assert_eq!(explicit, json!("<null> 1 k 0"));
    Ok(())
}

#[sqlx::test(fixtures("base"))]
async fn test_bash_job(db: Pool<Postgres>) -> anyhow::Result<()> {
    initialize_tracing().await;
    let server = ApiServer::start(db.clone()).await?;
    let port = server.addr.port();

    let content = r#"
msg="$1"
echo "hello $msg"
"#
    .to_owned();

    let job = RunJob::from(JobPayload::Code(RawCode {
        hash: None,
        content,
        path: None,
        lock: None,
        language: ScriptLang::Bash,
        cache_ttl: None,
        cache_ignore_s3_path: None,
        dedicated_worker: None,
        concurrency_settings: windmill_common::runnable_settings::ConcurrencySettings::default()
            .into(),
        debouncing_settings: windmill_common::runnable_settings::DebouncingSettings::default(),
        modules: None,
        tag: None,
    }))
    .arg("msg", json!("world"))
    .run_until_complete(&db, false, port)
    .await;
    assert_eq!(job.json_result(), Some(json!("hello world")));
    Ok(())
}

#[sqlx::test(fixtures("base", "wmill_cli_test"))]
async fn test_bash_wmill_variable_get(db: Pool<Postgres>) -> anyhow::Result<()> {
    initialize_tracing().await;
    let server = ApiServer::start(db.clone()).await?;
    let port = server.addr.port();

    // The bash script uses wmill CLI to get the variable value.
    // The worker sets WM_TOKEN, WM_WORKSPACE, and BASE_INTERNAL_URL as env vars,
    // and the CLI auto-configures from them when no workspace is explicitly set.
    // We point WMILL_CONFIG_DIR to a clean temp dir so no local active workspace interferes.
    let content = r#"
export WMILL_CONFIG_DIR=$(mktemp -d)
result=$(wmill variable get "u/test-user/test_var" --json | jq -r .value)
echo "$result"
"#
    .to_owned();

    let job = RunJob::from(JobPayload::Code(RawCode {
        hash: None,
        content,
        path: None,
        lock: None,
        language: ScriptLang::Bash,
        cache_ttl: None,
        cache_ignore_s3_path: None,
        dedicated_worker: None,
        concurrency_settings: windmill_common::runnable_settings::ConcurrencySettings::default()
            .into(),
        debouncing_settings: windmill_common::runnable_settings::DebouncingSettings::default(),
        modules: None,
        tag: None,
    }))
    .run_until_complete(&db, false, port)
    .await;
    assert_eq!(job.json_result(), Some(json!("hello from variable")));
    Ok(())
}

#[sqlx::test(fixtures("base", "wmill_cli_test"))]
async fn test_bash_wmill_resource_get(db: Pool<Postgres>) -> anyhow::Result<()> {
    initialize_tracing().await;
    let server = ApiServer::start(db.clone()).await?;
    let port = server.addr.port();

    // The bash script uses wmill CLI to get the resource value.
    // We point WMILL_CONFIG_DIR to a clean temp dir so no local active workspace interferes.
    let content = r#"
export WMILL_CONFIG_DIR=$(mktemp -d)
result=$(wmill resource get "u/test-user/test_res" --json | jq -c .value)
echo "$result"
"#
    .to_owned();

    let job = RunJob::from(JobPayload::Code(RawCode {
        hash: None,
        content,
        path: None,
        lock: None,
        language: ScriptLang::Bash,
        cache_ttl: None,
        cache_ignore_s3_path: None,
        dedicated_worker: None,
        concurrency_settings: windmill_common::runnable_settings::ConcurrencySettings::default()
            .into(),
        debouncing_settings: windmill_common::runnable_settings::DebouncingSettings::default(),
        modules: None,
        tag: None,
    }))
    .run_until_complete(&db, false, port)
    .await;
    // Bash echo outputs are returned as strings, so the JSON is a string value
    assert_eq!(
        job.json_result(),
        Some(json!("{\"host\":\"localhost\",\"port\":5432}"))
    );
    Ok(())
}

#[cfg(feature = "rlang")]
#[sqlx::test(fixtures("base"))]
async fn test_r_job(db: Pool<Postgres>) -> anyhow::Result<()> {
    initialize_tracing().await;
    let server = ApiServer::start(db.clone()).await?;
    let port = server.addr.port();

    let content = r#"
main <- function(msg) {
    return(paste("hello", msg))
}
"#
    .to_owned();

    let result = RunJob::from(JobPayload::Code(RawCode {
        hash: None,
        content,
        path: None,
        lock: None,
        language: ScriptLang::Rlang,
        cache_ttl: None,
        cache_ignore_s3_path: None,
        dedicated_worker: None,
        concurrency_settings: windmill_common::runnable_settings::ConcurrencySettings::default()
            .into(),
        debouncing_settings: windmill_common::runnable_settings::DebouncingSettings::default(),
        modules: None,
        tag: None,
    }))
    .arg("msg", json!("world"))
    .run_until_complete(&db, false, port)
    .await
    .json_result()
    .unwrap();

    assert_eq!(result, json!("hello world"));
    Ok(())
}

#[cfg(feature = "rlang")]
#[sqlx::test(fixtures("base", "wmill_cli_test"))]
async fn test_r_get_variable(db: Pool<Postgres>) -> anyhow::Result<()> {
    initialize_tracing().await;
    let server = ApiServer::start(db.clone()).await?;
    let port = server.addr.port();

    let content = r#"
main <- function() {
    return(get_variable("u/test-user/test_var"))
}
"#
    .to_owned();

    let result = RunJob::from(JobPayload::Code(RawCode {
        hash: None,
        content,
        path: None,
        lock: None,
        language: ScriptLang::Rlang,
        cache_ttl: None,
        cache_ignore_s3_path: None,
        dedicated_worker: None,
        concurrency_settings: windmill_common::runnable_settings::ConcurrencySettings::default()
            .into(),
        debouncing_settings: windmill_common::runnable_settings::DebouncingSettings::default(),
        modules: None,
        tag: None,
    }))
    .run_until_complete(&db, false, port)
    .await
    .json_result()
    .unwrap();

    assert_eq!(result, json!("hello from variable"));
    Ok(())
}

#[cfg(feature = "rlang")]
#[sqlx::test(fixtures("base", "wmill_cli_test"))]
async fn test_r_get_resource(db: Pool<Postgres>) -> anyhow::Result<()> {
    initialize_tracing().await;
    let server = ApiServer::start(db.clone()).await?;
    let port = server.addr.port();

    let content = r#"
main <- function() {
    return(get_resource("u/test-user/test_res"))
}
"#
    .to_owned();

    let result = RunJob::from(JobPayload::Code(RawCode {
        hash: None,
        content,
        path: None,
        lock: None,
        language: ScriptLang::Rlang,
        cache_ttl: None,
        cache_ignore_s3_path: None,
        dedicated_worker: None,
        concurrency_settings: windmill_common::runnable_settings::ConcurrencySettings::default()
            .into(),
        debouncing_settings: windmill_common::runnable_settings::DebouncingSettings::default(),
        modules: None,
        tag: None,
    }))
    .run_until_complete(&db, false, port)
    .await
    .json_result()
    .unwrap();

    assert_eq!(result, json!({"host": "localhost", "port": 5432}));
    Ok(())
}

#[cfg(feature = "nu")]
#[sqlx::test(fixtures("base"))]
async fn test_nu_job(db: Pool<Postgres>) -> anyhow::Result<()> {
    initialize_tracing().await;
    let server = ApiServer::start(db.clone()).await?;
    let port = server.addr.port();

    let content = r#"
def main [ msg: string ] {
    "hello " + $msg
}
"#
    .to_owned();

    let job = RunJob::from(JobPayload::Code(RawCode {
        hash: None,
        content,
        path: None,
        lock: None,
        language: ScriptLang::Nu,
        cache_ttl: None,
        cache_ignore_s3_path: None,
        dedicated_worker: None,
        concurrency_settings: windmill_common::runnable_settings::ConcurrencySettings::default()
            .into(),
        debouncing_settings: windmill_common::runnable_settings::DebouncingSettings::default(),
        modules: None,
        tag: None,
    }))
    .arg("msg", json!("world"))
    .run_until_complete(&db, false, port)
    .await;
    assert_eq!(job.json_result(), Some(json!("hello world")));
    Ok(())
}

#[cfg(feature = "nu")]
#[sqlx::test(fixtures("base"))]
async fn test_nu_job_full(db: Pool<Postgres>) -> anyhow::Result<()> {
    initialize_tracing().await;
    let server = ApiServer::start(db.clone()).await?;
    let port = server.addr.port();

    let content = r#"
def main [
  # Required
  ## Primitive
  a
  b: any
  c: bool
  d: float
  e: datetime
  f: string
  j: nothing
  ## Nesting
  g: record
  h: list<string>
  i: table
  # Optional
  m?
  n = "foo"
  o: any = "foo"
  p?: any
  # TODO: ...x
 ] {
    0
}
        "#
    .to_owned();

    let result = RunJob::from(JobPayload::Code(RawCode {
        hash: None,
        content,
        path: None,
        lock: None,
        language: ScriptLang::Nu,
        cache_ttl: None,
        cache_ignore_s3_path: None,
        dedicated_worker: None,
        concurrency_settings: windmill_common::runnable_settings::ConcurrencySettings::default()
            .into(),
        debouncing_settings: windmill_common::runnable_settings::DebouncingSettings::default(),
        modules: None,
        tag: None,
    }))
    .arg("a", json!("3"))
    .arg("b", json!("null"))
    .arg("c", json!(true))
    .arg("d", json!(3.0))
    .arg("e", json!("2024-09-24T10:00:00.000Z"))
    .arg("f", json!("str"))
    .arg("j", json!(null))
    .arg("g", json!({"a": 32}))
    .arg("h", json!(["foo"]))
    .arg(
        "i",
        json!([
            {"a": 1, "b": "foo", "c": true},
            {"a": 2, "b": "baz", "c": false}
        ]),
    )
    .arg("n", json!("baz"))
    .run_until_complete(&db, false, port)
    .await
    .json_result()
    .unwrap();

    assert_eq!(result, serde_json::json!(0));
    Ok(())
}

#[cfg(feature = "java")]
#[sqlx::test(fixtures("base"))]
async fn test_java_job(db: Pool<Postgres>) -> anyhow::Result<()> {
    initialize_tracing().await;
    let server = ApiServer::start(db.clone()).await?;
    let port = server.addr.port();

    let content = r#"
public class Main {
  public static Object main(
    // Primitive
    int a,
    float b,
    // Objects
    Integer age,
    Float d
    ){
    return "hello world";
  }
}

"#
    .to_owned();

    let job = RunJob::from(JobPayload::Code(RawCode {
        hash: None,
        content,
        path: None,
        lock: None,
        language: ScriptLang::Java,
        cache_ttl: None,
        cache_ignore_s3_path: None,
        dedicated_worker: None,
        concurrency_settings: windmill_common::runnable_settings::ConcurrencySettings::default()
            .into(),
        debouncing_settings: windmill_common::runnable_settings::DebouncingSettings::default(),
        modules: None,
        tag: None,
    }))
    .arg("a", json!(3))
    .arg("b", json!(3.0))
    .arg("age", json!(30))
    .arg("d", json!(3.0))
    .run_until_complete(&db, false, port)
    .await;
    assert_eq!(job.json_result(), Some(json!("hello world")));
    Ok(())
}

#[cfg(feature = "deno_core")]
#[sqlx::test(fixtures("base"))]
async fn test_nativets_job(db: Pool<Postgres>) -> anyhow::Result<()> {
    initialize_tracing().await;
    let server = ApiServer::start(db.clone()).await?;
    let port = server.addr.port();

    let content = r#"
export async function main(name: string): Promise<string> {
    return `hello ${name}`;
}
        "#
    .to_owned();

    let result = RunJob::from(JobPayload::Code(RawCode {
        hash: None,
        content,
        path: None,
        lock: None,
        language: ScriptLang::Nativets,
        cache_ttl: None,
        cache_ignore_s3_path: None,
        dedicated_worker: None,
        concurrency_settings: windmill_common::runnable_settings::ConcurrencySettings::default()
            .into(),
        debouncing_settings: windmill_common::runnable_settings::DebouncingSettings::default(),
        modules: None,
        tag: None,
    }))
    .arg("name", json!("world"))
    .run_until_complete(&db, false, port)
    .await
    .json_result()
    .unwrap();

    assert_eq!(result, serde_json::json!("hello world"));
    Ok(())
}

#[cfg(feature = "deno_core")]
#[sqlx::test(fixtures("base"))]
async fn test_nativets_job_with_args(db: Pool<Postgres>) -> anyhow::Result<()> {
    initialize_tracing().await;
    let server = ApiServer::start(db.clone()).await?;
    let port = server.addr.port();

    let content = r#"
export async function main(a: number, b: number): Promise<number> {
    return a + b;
}
        "#
    .to_owned();

    let result = RunJob::from(JobPayload::Code(RawCode {
        hash: None,
        content,
        path: None,
        lock: None,
        language: ScriptLang::Nativets,
        cache_ttl: None,
        cache_ignore_s3_path: None,
        dedicated_worker: None,
        concurrency_settings: windmill_common::runnable_settings::ConcurrencySettings::default()
            .into(),
        debouncing_settings: windmill_common::runnable_settings::DebouncingSettings::default(),
        modules: None,
        tag: None,
    }))
    .arg("a", json!(3))
    .arg("b", json!(7))
    .run_until_complete(&db, false, port)
    .await
    .json_result()
    .unwrap();

    assert_eq!(result, serde_json::json!(10));
    Ok(())
}

#[cfg(feature = "deno_core")]
#[sqlx::test(fixtures("base"))]
async fn test_nativets_job_object_return(db: Pool<Postgres>) -> anyhow::Result<()> {
    initialize_tracing().await;
    let server = ApiServer::start(db.clone()).await?;
    let port = server.addr.port();

    let content = r#"
export async function main(items: string[]): Promise<{ count: number; items: string[] }> {
    return { count: items.length, items };
}
        "#
    .to_owned();

    let result = RunJob::from(JobPayload::Code(RawCode {
        hash: None,
        content,
        path: None,
        lock: None,
        language: ScriptLang::Nativets,
        cache_ttl: None,
        cache_ignore_s3_path: None,
        dedicated_worker: None,
        concurrency_settings: windmill_common::runnable_settings::ConcurrencySettings::default()
            .into(),
        debouncing_settings: windmill_common::runnable_settings::DebouncingSettings::default(),
        modules: None,
        tag: None,
    }))
    .arg("items", json!(["a", "b", "c"]))
    .run_until_complete(&db, false, port)
    .await
    .json_result()
    .unwrap();

    assert_eq!(result, json!({"count": 3, "items": ["a", "b", "c"]}));
    Ok(())
}

#[cfg(feature = "deno_core")]
#[sqlx::test(fixtures("base"))]
async fn test_nativets_job_datetime(db: Pool<Postgres>) -> anyhow::Result<()> {
    initialize_tracing().await;
    let server = ApiServer::start(db.clone()).await?;
    let port = server.addr.port();

    // nativets passes Date-typed args as strings (no auto-conversion unlike Bun/Deno)
    let content = r#"
export async function main(a: Date) {
    return typeof a;
}
        "#
    .to_owned();

    let result = RunJob::from(JobPayload::Code(RawCode {
        hash: None,
        content,
        path: None,
        lock: None,
        language: ScriptLang::Nativets,
        cache_ttl: None,
        cache_ignore_s3_path: None,
        dedicated_worker: None,
        concurrency_settings: windmill_common::runnable_settings::ConcurrencySettings::default()
            .into(),
        debouncing_settings: windmill_common::runnable_settings::DebouncingSettings::default(),
        modules: None,
        tag: None,
    }))
    .arg("a", json!("2024-09-24T10:00:00.000Z"))
    .run_until_complete(&db, false, port)
    .await
    .json_result()
    .unwrap();

    assert_eq!(result, serde_json::json!("string"));
    Ok(())
}

#[sqlx::test(fixtures("base"))]
#[serial(pg_cache)]
async fn test_postgresql_job(db: Pool<Postgres>) -> anyhow::Result<()> {
    initialize_tracing().await;
    windmill_worker::pg_executor::clear_pg_cache().await;
    let server = ApiServer::start(db.clone()).await?;
    let port = server.addr.port();

    let content = r#"
-- $1 name
SELECT 'hello ' || $1::text AS result;
"#
    .to_owned();

    let result = RunJob::from(JobPayload::Code(RawCode {
        hash: None,
        content,
        path: None,
        lock: None,
        language: ScriptLang::Postgresql,
        cache_ttl: None,
        cache_ignore_s3_path: None,
        dedicated_worker: None,
        concurrency_settings: windmill_common::runnable_settings::ConcurrencySettings::default()
            .into(),
        debouncing_settings: windmill_common::runnable_settings::DebouncingSettings::default(),
        modules: None,
        tag: None,
    }))
    .arg("name", json!("world"))
    .arg(
        "database",
        json!({"host": "localhost", "port": 5432, "dbname": "windmill", "user": "postgres", "password": "changeme"}),
    )
    .run_until_complete(&db, false, port)
    .await
    .json_result()
    .unwrap();

    assert_eq!(result, json!([{"result": "hello world"}]));
    Ok(())
}

/// The typechecker runs a `-- prepare` block's `SET search_path` for real. Quoting that Windmill's
/// statement splitters read differently from Postgres can hide a second command in it, which
/// only the simple-query protocol would run.
#[sqlx::test(fixtures("base"))]
#[serial(pg_cache)]
async fn test_postgresql_prepare_search_path_runs_one_command(
    db: Pool<Postgres>,
) -> anyhow::Result<()> {
    initialize_tracing().await;
    windmill_worker::pg_executor::clear_pg_cache().await;
    let server = ApiServer::start(db.clone()).await?;
    let port = server.addr.port();
    sqlx::query("CREATE TABLE public.prepare_victim (x int)")
        .execute(&db)
        .await?;
    let dbname = db.connect_options().get_database().unwrap().to_string();

    let content = r#"-- prepare
SET search_path TO E'\'', "a\"; DROP TABLE public.prepare_victim; --"'
SELECT 1 AS one
"#
    .to_owned();

    RunJob::from(JobPayload::Code(RawCode {
        hash: None,
        content,
        path: None,
        lock: None,
        language: ScriptLang::Postgresql,
        cache_ttl: None,
        cache_ignore_s3_path: None,
        dedicated_worker: None,
        concurrency_settings: windmill_common::runnable_settings::ConcurrencySettings::default()
            .into(),
        debouncing_settings: windmill_common::runnable_settings::DebouncingSettings::default(),
        modules: None,
        tag: None,
    }))
    .arg(
        "database",
        json!({"host": "localhost", "port": 5432, "dbname": dbname, "user": "postgres", "password": "changeme"}),
    )
    .run_until_complete(&db, false, port)
    .await;

    let survived: bool =
        sqlx::query_scalar("SELECT to_regclass('public.prepare_victim') IS NOT NULL")
            .fetch_one(&db)
            .await?;
    assert!(survived, "a command hidden in SET search_path ran");
    Ok(())
}

#[sqlx::test(fixtures("base"))]
#[serial(pg_cache)]
async fn test_postgresql_cached_connection_resets_session(
    db: Pool<Postgres>,
) -> anyhow::Result<()> {
    use std::sync::atomic::Ordering;
    use windmill_worker::pg_executor::{clear_pg_cache, CACHE_HITS};

    initialize_tracing().await;

    // Clear stale connections from prior tests.
    clear_pg_cache().await;

    let server = ApiServer::start(db.clone()).await?;
    let port = server.addr.port();

    let hits_before = CACHE_HITS.load(Ordering::Relaxed);

    let db_arg = json!({"host": "localhost", "port": 5432, "dbname": "windmill", "user": "postgres", "password": "changeme"});

    let make_pg_job = |content: String| {
        RunJob::from(JobPayload::Code(RawCode {
            hash: None,
            content,
            path: None,
            lock: None,
            language: ScriptLang::Postgresql,
            cache_ttl: None,
            cache_ignore_s3_path: None,
            dedicated_worker: None,
            concurrency_settings: windmill_common::runnable_settings::ConcurrencySettings::default(
            )
            .into(),
            debouncing_settings: windmill_common::runnable_settings::DebouncingSettings::default(),
            modules: None,
            tag: None,
        }))
        .arg("database", db_arg.clone())
    };

    // Run 3 jobs against the same database resource so that at least the
    // second→third transition exercises the cached-connection path.
    //
    // Job 1: warm up — creates and (if eligible) caches the connection.
    let result1 = make_pg_job("SELECT 1 as n;".into())
        .run_until_complete(&db, false, port)
        .await
        .json_result()
        .unwrap();
    assert_eq!(result1, json!([{"n": 1}]));

    // Job 2: mutate session state — set a custom search_path.
    let result2 = make_pg_job(
        "SET search_path TO pg_catalog;\nSELECT current_setting('search_path') as sp;".into(),
    )
    .run_until_complete(&db, false, port)
    .await
    .json_result()
    .unwrap();
    assert_eq!(
        result2,
        json!([{"sp": "pg_catalog"}]),
        "second job should see the custom search_path it just set"
    );

    // Job 3: read search_path — RESET ALL (on cached conn) should have restored
    // the default.
    let result3 = make_pg_job("SELECT current_setting('search_path') as sp;".into())
        .run_until_complete(&db, false, port)
        .await
        .json_result()
        .unwrap();
    let sp = result3[0]["sp"].as_str().unwrap();
    assert_ne!(
        sp, "pg_catalog",
        "search_path must be reset between jobs, got: {sp}"
    );

    // Verify the cached-connection path was actually exercised.
    let hits_after = CACHE_HITS.load(Ordering::Relaxed);
    assert!(
        hits_after > hits_before,
        "expected at least one cache hit across the 3 jobs, got {hits_before} -> {hits_after}"
    );

    Ok(())
}

/// The idle cached connection must not hold the server slot a job's own
/// connection needs. A role limited to one connection stands in for a
/// session-mode pooler with one slot, where the second job would wait forever
/// instead of failing.
#[sqlx::test(fixtures("base"))]
#[serial(pg_cache)]
async fn test_postgresql_cached_connection_released_for_other_key(
    db: Pool<Postgres>,
) -> anyhow::Result<()> {
    use windmill_worker::pg_executor::clear_pg_cache;

    initialize_tracing().await;
    clear_pg_cache().await;

    sqlx::query(
        "DO $$ BEGIN
           IF NOT EXISTS (SELECT 1 FROM pg_roles WHERE rolname = 'wm_pg_cache_one_conn') THEN
             CREATE ROLE wm_pg_cache_one_conn LOGIN PASSWORD 'changeme' CONNECTION LIMIT 1;
           END IF;
         END $$",
    )
    .execute(&db)
    .await?;

    let server = ApiServer::start(db.clone()).await?;
    let port = server.addr.port();

    // Keys for the same role: one pool scope when only the sslmode differs, two
    // when the database does, which the role's limit still counts together.
    let run = |dbname: &str, sslmode: &str| {
        RunJob::from(JobPayload::Code(RawCode {
            hash: None,
            content: "SELECT 1 as n;".into(),
            path: None,
            lock: None,
            language: ScriptLang::Postgresql,
            cache_ttl: None,
            cache_ignore_s3_path: None,
            dedicated_worker: None,
            concurrency_settings: windmill_common::runnable_settings::ConcurrencySettings::default(
            )
            .into(),
            debouncing_settings: windmill_common::runnable_settings::DebouncingSettings::default(),
            modules: None,
            tag: None,
        }))
        .arg(
            "database",
            json!({"host": "localhost", "port": 5432, "dbname": dbname,
                   "user": "wm_pg_cache_one_conn", "password": "changeme", "sslmode": sslmode}),
        )
        .run_until_complete(&db, false, port)
    };

    // The evicted connection's backend exits asynchronously, so a fresh
    // connection can briefly still count it. Retrying absorbs that; without the
    // eviction the cached connection stays open for 60s and every retry fails.
    for (dbname, sslmode) in [
        ("windmill", "disable"),
        ("windmill", "prefer"),
        ("postgres", "disable"),
        ("windmill", "disable"),
    ] {
        let mut result = json!(null);
        for _ in 0..5 {
            result = run(dbname, sslmode).await.json_result().unwrap();
            if result == json!([{"n": 1}]) {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(200)).await;
        }
        assert_eq!(result, json!([{"n": 1}]), "{dbname} sslmode={sslmode}");
    }

    clear_pg_cache().await;
    Ok(())
}

/// A transaction a script leaves open must not carry over into the next job
/// that would reuse the connection.
#[sqlx::test(fixtures("base"))]
#[serial(pg_cache)]
async fn test_postgresql_open_transaction_not_reused(db: Pool<Postgres>) -> anyhow::Result<()> {
    use windmill_worker::pg_executor::clear_pg_cache;

    initialize_tracing().await;
    clear_pg_cache().await;

    let server = ApiServer::start(db.clone()).await?;
    let port = server.addr.port();
    let dbname: String = sqlx::query_scalar("SELECT current_database()")
        .fetch_one(&db)
        .await?;

    let run = |content: &str| {
        RunJob::from(JobPayload::Code(RawCode {
            hash: None,
            content: content.to_string(),
            path: None,
            lock: None,
            language: ScriptLang::Postgresql,
            cache_ttl: None,
            cache_ignore_s3_path: None,
            dedicated_worker: None,
            concurrency_settings: windmill_common::runnable_settings::ConcurrencySettings::default(
            )
            .into(),
            debouncing_settings: windmill_common::runnable_settings::DebouncingSettings::default(),
            modules: None,
            tag: None,
        }))
        .arg(
            "database",
            json!({"host": "localhost", "port": 5432, "dbname": dbname, "user": "postgres", "password": "changeme"}),
        )
        .run_until_complete(&db, false, port)
    };

    run("SELECT 1 as n;").await.json_result().unwrap();
    let opened = run("BEGIN; SELECT 1 as n;").await.json_result().unwrap();
    assert_eq!(opened, json!([{"n": 1}]));
    run("SELECT 2 as n;").await.json_result().unwrap();

    // A connection kept in the cache with the transaction open would sit idle
    // in it, holding its locks, and run the next job inside it.
    let mut idle_in_transaction = -1;
    for _ in 0..20 {
        idle_in_transaction = sqlx::query_scalar::<_, i64>(
            "SELECT count(*) FROM pg_stat_activity
             WHERE datname = current_database() AND state LIKE 'idle in transaction%'",
        )
        .fetch_one(&db)
        .await?;
        if idle_in_transaction == 0 {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    }
    assert_eq!(idle_in_transaction, 0);

    clear_pg_cache().await;
    Ok(())
}

/// Closing the connection of a cancelled job does not stop its query: the server
/// only notices once it next writes to the client.
#[sqlx::test(fixtures("base"))]
#[serial(pg_cache)]
async fn test_postgresql_cancelled_job_stops_its_query(db: Pool<Postgres>) -> anyhow::Result<()> {
    use windmill_worker::pg_executor::clear_pg_cache;

    initialize_tracing().await;
    clear_pg_cache().await;

    let server = ApiServer::start(db.clone()).await?;
    let port = server.addr.port();
    let dbname: String = sqlx::query_scalar("SELECT current_database()")
        .fetch_one(&db)
        .await?;
    let still_running = "SELECT count(*) FROM pg_stat_activity
         WHERE datname = current_database() AND state = 'active'
           AND pid <> pg_backend_pid() AND query LIKE '%pg_sleep(30)%'";

    let cancelled = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let job = RunJob::from(JobPayload::Code(RawCode {
        hash: None,
        content: "SELECT pg_sleep(30);".to_string(),
        path: None,
        lock: None,
        language: ScriptLang::Postgresql,
        cache_ttl: None,
        cache_ignore_s3_path: None,
        dedicated_worker: None,
        concurrency_settings: windmill_common::runnable_settings::ConcurrencySettings::default()
            .into(),
        debouncing_settings: windmill_common::runnable_settings::DebouncingSettings::default(),
        modules: None,
        tag: None,
    }))
    .arg(
        "database",
        json!({"host": "localhost", "port": 5432, "dbname": dbname, "user": "postgres", "password": "changeme"}),
    )
    .run_until_complete_with(&db, false, port, |id| {
        let (db, cancelled) = (db.clone(), cancelled.clone());
        async move {
            tokio::spawn(async move {
                while sqlx::query_scalar::<_, i64>(still_running)
                    .fetch_one(&db)
                    .await
                    .unwrap()
                    == 0
                {
                    tokio::time::sleep(std::time::Duration::from_millis(50)).await;
                }
                sqlx::query("UPDATE v2_job_queue SET canceled_by = 'test-user' WHERE id = $1")
                    .bind(id)
                    .execute(&db)
                    .await
                    .unwrap();
                cancelled.store(true, std::sync::atomic::Ordering::Relaxed);
            });
        }
    })
    .await;
    assert!(!job.success);
    // Otherwise the job failed before its query ran, and there was nothing to stop.
    assert!(cancelled.load(std::sync::atomic::Ordering::Relaxed));

    let mut running = -1;
    for _ in 0..50 {
        running = sqlx::query_scalar::<_, i64>(still_running)
            .fetch_one(&db)
            .await?;
        if running == 0 {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    }
    assert_eq!(running, 0);

    clear_pg_cache().await;
    Ok(())
}

/// A worker alternating between two databases keeps a connection for each.
#[sqlx::test(fixtures("base"))]
#[serial(pg_cache)]
async fn test_postgresql_cache_keeps_a_connection_per_database(
    db: Pool<Postgres>,
) -> anyhow::Result<()> {
    use std::sync::atomic::Ordering;
    use windmill_worker::pg_executor::{clear_pg_cache, CACHE_HITS};

    initialize_tracing().await;
    clear_pg_cache().await;

    let server = ApiServer::start(db.clone()).await?;
    let port = server.addr.port();

    let run = |dbname: &str| {
        RunJob::from(JobPayload::Code(RawCode {
            hash: None,
            content: "SELECT current_database() as d;".into(),
            path: None,
            lock: None,
            language: ScriptLang::Postgresql,
            cache_ttl: None,
            cache_ignore_s3_path: None,
            dedicated_worker: None,
            concurrency_settings: windmill_common::runnable_settings::ConcurrencySettings::default(
            )
            .into(),
            debouncing_settings: windmill_common::runnable_settings::DebouncingSettings::default(),
            modules: None,
            tag: None,
        }))
        .arg(
            "database",
            json!({"host": "localhost", "port": 5432, "dbname": dbname,
                   "user": "postgres", "password": "changeme"}),
        )
        .run_until_complete(&db, false, port)
    };

    let hits_before = CACHE_HITS.load(Ordering::Relaxed);
    for dbname in ["windmill", "postgres", "windmill", "postgres"] {
        let result = run(dbname).await.json_result().unwrap();
        assert_eq!(result, json!([{"d": dbname}]));
    }
    let hits = CACHE_HITS.load(Ordering::Relaxed) - hits_before;
    assert_eq!(
        hits, 2,
        "the last two jobs should reuse a cached connection"
    );

    clear_pg_cache().await;
    Ok(())
}

/// Runs multiple PG jobs through a SINGLE worker (like production) to verify
/// that SET ROLE / search_path changes do not leak across jobs.
#[sqlx::test(fixtures("base"))]
#[serial(pg_cache)]
async fn test_postgresql_single_worker_session_isolation(db: Pool<Postgres>) -> anyhow::Result<()> {
    use std::sync::atomic::Ordering;
    use windmill_common::worker::Connection;
    use windmill_worker::pg_executor::{clear_pg_cache, CACHE_HITS};

    initialize_tracing().await;
    clear_pg_cache().await;

    let server = ApiServer::start(db.clone()).await?;
    let port = server.addr.port();

    let hits_before = CACHE_HITS.load(Ordering::Relaxed);

    let db_arg = json!({"host": "localhost", "port": 5432, "dbname": "windmill", "user": "postgres", "password": "changeme"});

    let make_pg_job = |content: String| {
        RunJob::from(JobPayload::Code(RawCode {
            hash: None,
            content,
            path: None,
            lock: None,
            language: ScriptLang::Postgresql,
            cache_ttl: None,
            cache_ignore_s3_path: None,
            dedicated_worker: None,
            concurrency_settings: windmill_common::runnable_settings::ConcurrencySettings::default(
            )
            .into(),
            debouncing_settings: windmill_common::runnable_settings::DebouncingSettings::default(),
            modules: None,
            tag: None,
        }))
        .arg("database", db_arg.clone())
    };

    // Push all 3 jobs into the queue BEFORE starting the worker, so a single
    // worker processes them all sequentially — matching production behaviour.
    let id1 = make_pg_job("SELECT current_user as cu;".into())
        .push(&db)
        .await;
    let id2 = make_pg_job("SET ROLE postgres;\nSET search_path TO pg_catalog;\nSELECT current_user as cu, current_setting('search_path') as sp;".into())
        .push(&db)
        .await;
    let id3 =
        make_pg_job("SELECT current_user as cu, current_setting('search_path') as sp;".into())
            .push(&db)
            .await;

    // Run ONE worker that processes all three jobs.
    let ids = [id1, id2, id3];
    let listener = listen_for_completed_jobs(&db).await;
    in_test_worker(
        Connection::Sql(db.clone()),
        async {
            use futures::StreamExt;
            let mut remaining = ids
                .iter()
                .copied()
                .collect::<std::collections::HashSet<_>>();
            let mut listener = listener;
            while !remaining.is_empty() {
                if let Some(id) = listener.next().await {
                    remaining.remove(&id);
                }
            }
        },
        port,
    )
    .await;

    let r1 = completed_job(id1, &db).await.json_result().unwrap();
    let r2 = completed_job(id2, &db).await.json_result().unwrap();
    let r3 = completed_job(id3, &db).await.json_result().unwrap();

    // Job 1: baseline — should be the connecting user (postgres)
    assert_eq!(r1[0]["cu"], "postgres");

    // Job 2: SET ROLE + SET search_path took effect within the job
    assert_eq!(r2[0]["sp"], "pg_catalog");

    // Job 3: neither the role nor the search_path should leak from job 2
    let cu3 = r3[0]["cu"].as_str().unwrap();
    let sp3 = r3[0]["sp"].as_str().unwrap();
    assert_eq!(
        cu3, "postgres",
        "SET ROLE must not leak across jobs, got: {cu3}"
    );
    assert_ne!(
        sp3, "pg_catalog",
        "search_path must not leak across jobs, got: {sp3}"
    );

    // Verify caching actually happened (jobs 2 and 3 should hit the cache).
    let hits_after = CACHE_HITS.load(Ordering::Relaxed);
    assert!(
        hits_after > hits_before,
        "expected cache hits, got {hits_before} -> {hits_after}"
    );

    Ok(())
}

/// Runs 100 varied PG jobs through a single worker, verifying every job
/// succeeds, the cache is used for 99 of them, and session state never leaks.
#[sqlx::test(fixtures("base"))]
#[serial(pg_cache)]
async fn test_postgresql_100_jobs_cached(db: Pool<Postgres>) -> anyhow::Result<()> {
    use std::sync::atomic::Ordering;
    use windmill_worker::pg_executor::{clear_pg_cache, CACHE_HITS};

    initialize_tracing().await;
    clear_pg_cache().await;

    let server = ApiServer::start(db.clone()).await?;
    let port = server.addr.port();

    let hits_before = CACHE_HITS.load(Ordering::Relaxed);

    let db_arg = json!({"host": "localhost", "port": 5432, "dbname": "windmill", "user": "postgres", "password": "changeme"});

    let make_pg_job = |content: String| {
        RunJob::from(JobPayload::Code(RawCode {
            hash: None,
            content,
            path: None,
            lock: None,
            language: ScriptLang::Postgresql,
            cache_ttl: None,
            cache_ignore_s3_path: None,
            dedicated_worker: None,
            concurrency_settings: windmill_common::runnable_settings::ConcurrencySettings::default(
            )
            .into(),
            debouncing_settings: windmill_common::runnable_settings::DebouncingSettings::default(),
            modules: None,
            tag: None,
        }))
        .arg("database", db_arg.clone())
    };

    const N: usize = 100;
    let mut ids = Vec::with_capacity(N);

    // Push 100 varied jobs — mix of session-mutating and read-only queries.
    for i in 0..N {
        let content = match i % 5 {
            // Plain SELECT with different values each time
            0 => format!("SELECT {} as n, current_user as cu, current_setting('search_path') as sp;", i),
            // SET search_path then read it
            1 => format!("SET search_path TO pg_catalog;\nSELECT {} as n, current_setting('search_path') as sp;", i),
            // SET ROLE then read it
            2 => "SET ROLE postgres;\nSELECT current_user as cu;".to_string(),
            // Multi-statement
            3 => format!("SELECT 1;\nSELECT {} as n;", i),
            // Read-only with math
            _ => format!("SELECT {} + {} as n;", i, i * 2),
        };
        ids.push(make_pg_job(content).push(&db).await);
    }

    run_on_one_worker(&db, port, &ids).await;

    // Verify all 100 jobs succeeded.
    for (i, id) in ids.iter().enumerate() {
        let cjob = completed_job(*id, &db).await;
        assert!(cjob.success, "job {i} (id={id}) failed: {:?}", cjob.result);
    }

    // Spot-check: jobs that followed a SET search_path should NOT see pg_catalog.
    // Pattern: job i%5==1 sets search_path, job i%5==2 follows — should be clean.
    for i in (2..N).step_by(5) {
        let cjob = completed_job(ids[i], &db).await;
        let result = cjob.json_result().unwrap();
        let cu = result[0]["cu"].as_str().unwrap_or("N/A");
        assert_eq!(cu, "postgres", "job {i}: SET ROLE leaked, got {cu}");
    }
    for i in (0..N).step_by(5) {
        let cjob = completed_job(ids[i], &db).await;
        let result = cjob.json_result().unwrap();
        let sp = result[0]["sp"].as_str().unwrap_or("N/A");
        assert_ne!(sp, "pg_catalog", "job {i}: search_path leaked, got {sp}");
    }

    // Verify caching: first job creates the connection, remaining 99 should hit cache.
    let hits_after = CACHE_HITS.load(Ordering::Relaxed);
    let new_hits = hits_after - hits_before;
    assert!(
        new_hits >= (N as u64 - 1),
        "expected at least {} cache hits, got {new_hits}",
        N - 1
    );

    Ok(())
}

/// Cover the (Value × arg_t) combinations that #8988 broke. Each shape mirrors
/// what the windmill-client SDK or a hand-written PG script can emit:
///
/// - bare `$N` with no inline cast and no `-- $N name (type)` declaration
///   (parser defaults the otyp to "text"). The user's value can be any JSON
///   shape; the eventual column type is whatever the SQL context implies.
/// - inline `$N::TYPE` casts (the SDK's default for bare `${value}`).
/// - `CAST($N AS T)` syntax (the SDK strips its own cast when this pattern
///   surrounds the value, so the parser sees a bare `$N`).
/// - explicit declaration: `-- $N name (type)`.
///
/// Pre-fix, the dispatch asserted `Type::TEXT` for parser-defaulted args, so
/// e.g. a `Value::Bool` bound to `Box<bool>` failed at the encoder with
/// "cannot convert between the Rust type `bool` and the Postgres type `text`"
/// before the query ever reached the server.
#[sqlx::test(fixtures("base"))]
#[serial(pg_cache)]
async fn test_postgresql_arg_type_combinations(db: Pool<Postgres>) -> anyhow::Result<()> {
    use windmill_worker::pg_executor::clear_pg_cache;

    initialize_tracing().await;
    clear_pg_cache().await;

    let server = ApiServer::start(db.clone()).await?;
    let port = server.addr.port();

    let db_arg = json!({"host": "localhost", "port": 5432, "dbname": "windmill", "user": "postgres", "password": "changeme"});

    let make_pg_job = |content: String| {
        RunJob::from(JobPayload::Code(RawCode {
            hash: None,
            content,
            path: None,
            lock: None,
            language: ScriptLang::Postgresql,
            cache_ttl: None,
            cache_ignore_s3_path: None,
            dedicated_worker: None,
            concurrency_settings: windmill_common::runnable_settings::ConcurrencySettings::default(
            )
            .into(),
            debouncing_settings: windmill_common::runnable_settings::DebouncingSettings::default(),
            modules: None,
            tag: None,
        }))
        .arg("database", db_arg.clone())
    };

    // Build a fresh schema for this test so we don't trip over prior runs.
    let setup = r#"
DROP SCHEMA IF EXISTS wm_pg_arg_combo_test CASCADE;
CREATE SCHEMA wm_pg_arg_combo_test;
CREATE TABLE wm_pg_arg_combo_test.bugbool (flag bool);
CREATE TABLE wm_pg_arg_combo_test.sdkbug (n int, f double precision);
CREATE TABLE wm_pg_arg_combo_test.bugmix (id int, name text, payload jsonb, tags text[]);
CREATE TABLE wm_pg_arg_combo_test.allcols (
  c_bool bool,
  c_int2 smallint,
  c_int4 int,
  c_int8 bigint,
  c_float4 real,
  c_float8 double precision,
  c_numeric numeric,
  c_text text,
  c_varchar varchar(64),
  c_uuid uuid,
  c_date date,
  c_time time,
  c_ts timestamp,
  c_tstz timestamptz,
  c_json json,
  c_jsonb jsonb,
  c_int_arr int[],
  c_text_arr text[]
);
CREATE TYPE wm_pg_arg_combo_test.color AS ENUM ('red','green','blue');
CREATE TABLE wm_pg_arg_combo_test.enumtbl (c wm_pg_arg_combo_test.color);
"#;
    let setup_id = make_pg_job(setup.to_owned()).push(&db).await;

    // Each case: (name, content, args, expected_result)
    let cases: Vec<(&str, String, serde_json::Value, serde_json::Value)> = vec![
        // === parser-default "text" otyp (bare $N), value drives the binding ===
        (
            "bool via CAST AS bool (parser default text)",
            "-- $1 arg1\nINSERT INTO wm_pg_arg_combo_test.bugbool VALUES (CAST($1 AS bool)) RETURNING flag".to_owned(),
            json!({"arg1": true}),
            json!([{"flag": true}]),
        ),
        (
            "bare $1 with bool into bool col",
            "-- $1 arg1\nINSERT INTO wm_pg_arg_combo_test.bugbool VALUES ($1) RETURNING flag".to_owned(),
            json!({"arg1": false}),
            json!([{"flag": false}]),
        ),
        (
            "bare $1 with bool into text via implicit cast bool->text",
            "-- $1 arg1\nSELECT $1::text AS s".to_owned(),
            json!({"arg1": true}),
            json!([{"s": "true"}]),
        ),
        (
            "bare $1 with int into text via implicit cast int->text",
            "-- $1 arg1\nSELECT $1::text AS s".to_owned(),
            json!({"arg1": 42}),
            json!([{"s": "42"}]),
        ),
        (
            "object via CAST AS jsonb (parser default text)",
            "-- $1 arg1\nSELECT CAST($1 AS jsonb) AS v".to_owned(),
            json!({"arg1": {"k": 1}}),
            json!([{"v": {"k": 1}}]),
        ),
        (
            "string '42' via CAST AS int (parser default text)",
            "-- $1 arg1\nSELECT CAST($1 AS int) AS v".to_owned(),
            json!({"arg1": "42"}),
            json!([{"v": 42}]),
        ),
        (
            "NULL into bool col via CAST",
            "-- $1 arg1\nINSERT INTO wm_pg_arg_combo_test.bugbool VALUES (CAST($1 AS bool)) RETURNING flag".to_owned(),
            json!({"arg1": null}),
            json!([{"flag": null}]),
        ),
        // === SDK happy path — inline ::TYPE injected by the client ===
        (
            "SDK shape: $1::BIGINT, $2::DOUBLE PRECISION",
            "-- $1 arg1\n-- $2 arg2\nINSERT INTO wm_pg_arg_combo_test.sdkbug VALUES ($1::BIGINT, $2::DOUBLE PRECISION) RETURNING n, f".to_owned(),
            json!({"arg1": 42, "arg2": 3.14}),
            json!([{"n": 42, "f": 3.14}]),
        ),
        (
            "SDK shape: $1::TEXT with int target via explicit ::int",
            "-- $1 arg1\nSELECT $1::TEXT::int AS v".to_owned(),
            json!({"arg1": "7"}),
            json!([{"v": 7}]),
        ),
        // === explicit declaration -- $N name (type) ===
        (
            "explicit decl (text)",
            "-- $1 arg1 (text)\nSELECT $1 AS v".to_owned(),
            json!({"arg1": "hello"}),
            json!([{"v": "hello"}]),
        ),
        (
            "explicit decl (jsonb) with object",
            "-- $1 arg1 (jsonb)\nSELECT $1 AS v".to_owned(),
            json!({"arg1": {"k": [1, 2]}}),
            json!([{"v": {"k": [1, 2]}}]),
        ),
        // === mixed args: int, text, jsonb, text[] ===
        (
            "mixed: int + text + jsonb + text[]",
            "-- $1 arg1\n-- $2 arg2\n-- $3 arg3\n-- $4 arg4\nINSERT INTO wm_pg_arg_combo_test.bugmix VALUES ($1::int, $2::text, $3::jsonb, $4::text[]) RETURNING *".to_owned(),
            json!({"arg1": 7, "arg2": "hello", "arg3": {"k": 1}, "arg4": ["a", "b"]}),
            json!([{"id": 7, "name": "hello", "payload": {"k": 1}, "tags": ["a", "b"]}]),
        ),

        // === Every PG type, SDK happy path (inline ::TYPE) ===
        (
            "all PG types via inline casts",
            r#"-- $1 arg1
-- $2 arg2
-- $3 arg3
-- $4 arg4
-- $5 arg5
-- $6 arg6
-- $7 arg7
-- $8 arg8
-- $9 arg9
-- $10 arg10
-- $11 arg11
-- $12 arg12
-- $13 arg13
-- $14 arg14
-- $15 arg15
-- $16 arg16
-- $17 arg17
-- $18 arg18
INSERT INTO wm_pg_arg_combo_test.allcols VALUES (
  $1::bool, $2::int2, $3::int4, $4::int8,
  $5::real, $6::double precision, $7::numeric,
  $8::text, $9::varchar,
  $10::uuid, $11::date, $12::time, $13::timestamp, $14::timestamptz,
  $15::json, $16::jsonb,
  $17::int[], $18::text[]
) RETURNING c_bool, c_int4, c_int8, c_text, c_uuid, c_int_arr"#.to_owned(),
            json!({
                "arg1": true, "arg2": 1, "arg3": 2, "arg4": 3,
                "arg5": 1.5, "arg6": 2.5, "arg7": 3.14,
                "arg8": "hello", "arg9": "varhello",
                "arg10": "550e8400-e29b-41d4-a716-446655440000",
                "arg11": "2024-01-15", "arg12": "10:30:00",
                "arg13": "2024-01-15T10:30:00", "arg14": "2024-01-15T10:30:00Z",
                "arg15": {"k": 1}, "arg16": {"k": 2},
                "arg17": [1,2,3], "arg18": ["a","b"]
            }),
            json!([{"c_bool": true, "c_int4": 2, "c_int8": 3, "c_text": "hello",
                    "c_uuid": "550e8400-e29b-41d4-a716-446655440000",
                    "c_int_arr": [1,2,3]}]),
        ),

        // === Every PG type, declaration-style otyp (Python SDK shape) ===
        (
            "all PG types via -- $N name (TYPE) decls",
            r#"-- $1 arg1 (bool)
-- $2 arg2 (int2)
-- $3 arg3 (int4)
-- $4 arg4 (int8)
-- $5 arg5 (real)
-- $6 arg6 (float8)
-- $7 arg7 (numeric)
-- $8 arg8 (text)
-- $9 arg9 (varchar)
-- $10 arg10 (uuid)
-- $11 arg11 (date)
-- $12 arg12 (time)
-- $13 arg13 (timestamp)
-- $14 arg14 (timestamptz)
-- $15 arg15 (json)
-- $16 arg16 (jsonb)
-- $17 arg17 (int[])
-- $18 arg18 (text[])
INSERT INTO wm_pg_arg_combo_test.allcols VALUES (
  $1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13, $14, $15, $16, $17, $18
) RETURNING c_bool, c_int4, c_int8, c_text, c_int_arr, c_text_arr"#.to_owned(),
            json!({
                "arg1": false, "arg2": 4, "arg3": 5, "arg4": 6,
                "arg5": 1.5, "arg6": 2.5, "arg7": 3.14,
                "arg8": "world", "arg9": "varworld",
                "arg10": "550e8400-e29b-41d4-a716-446655440000",
                "arg11": "2024-01-15", "arg12": "10:30:00",
                "arg13": "2024-01-15T10:30:00", "arg14": "2024-01-15T10:30:00Z",
                "arg15": [1,2], "arg16": [3,4],
                "arg17": [10,20], "arg18": ["x","y"]
            }),
            json!([{"c_bool": false, "c_int4": 5, "c_int8": 6, "c_text": "world",
                    "c_int_arr": [10,20], "c_text_arr": ["x","y"]}]),
        ),

        // === Edge values per type ===
        ("int8 negative", "-- $1 arg1\nSELECT $1::int8 AS v".to_owned(), json!({"arg1": -42}), json!([{"v": -42}])),
        ("int8 zero",     "-- $1 arg1\nSELECT $1::int8 AS v".to_owned(), json!({"arg1": 0}), json!([{"v": 0}])),
        ("int4 max",      "-- $1 arg1\nSELECT $1::int4 AS v".to_owned(), json!({"arg1": 2147483647i64}), json!([{"v": 2147483647i64}])),
        ("int8 max",      "-- $1 arg1\nSELECT $1::int8 AS v".to_owned(), json!({"arg1": 9223372036854775807i64}), json!([{"v": 9223372036854775807i64}])),
        ("float8 fraction", "-- $1 arg1\nSELECT $1::float8 AS v".to_owned(), json!({"arg1": 0.1 + 0.2}), json!([{"v": 0.1 + 0.2}])),
        ("empty string", "-- $1 arg1\nSELECT $1::text AS v".to_owned(), json!({"arg1": ""}), json!([{"v": ""}])),
        ("empty array",  "-- $1 arg1\nSELECT $1::int[] AS v".to_owned(), json!({"arg1": []}), json!([{"v": []}])),
        ("empty object", "-- $1 arg1\nSELECT $1::jsonb AS v".to_owned(), json!({"arg1": {}}), json!([{"v": {}}])),

        // === Bool roundtrip across every shape ===
        ("Bool/bare $1 → bool col", "-- $1 arg1\nSELECT $1 AS v".to_owned(), json!({"arg1": true}), json!([{"v": true}])),
        ("Bool/inline ::bool",      "-- $1 arg1\nSELECT $1::bool AS v".to_owned(), json!({"arg1": true}), json!([{"v": true}])),
        ("Bool/decl (bool)",        "-- $1 arg1 (bool)\nSELECT $1 AS v".to_owned(), json!({"arg1": true}), json!([{"v": true}])),
        ("Bool/CAST AS bool",       "-- $1 arg1\nSELECT CAST($1 AS bool) AS v".to_owned(), json!({"arg1": false}), json!([{"v": false}])),
        ("Bool/CAST AS bool inside SELECT","-- $1 arg1\nSELECT CAST($1 AS bool) AS v WHERE CAST($1 AS bool) IS NOT NULL".to_owned(), json!({"arg1": true}), json!([{"v": true}])),

        // === Object/Array via CAST AS jsonb (regression: non-text otyp via CAST) ===
        ("Object via CAST AS jsonb", "-- $1 arg1\nSELECT CAST($1 AS jsonb) AS v".to_owned(), json!({"arg1": {"a":1,"b":[2,3]}}), json!([{"v": {"a":1,"b":[2,3]}}])),
        ("Array via CAST AS jsonb",  "-- $1 arg1\nSELECT CAST($1 AS jsonb) AS v".to_owned(), json!({"arg1": [1,"two",{"three":3}]}), json!([{"v": [1,"two",{"three":3}]}])),
        ("Object inline ::json",     "-- $1 arg1\nSELECT $1::json AS v".to_owned(), json!({"arg1": {"k":1}}), json!([{"v": {"k":1}}])),
        ("Object decl (jsonb)",      "-- $1 arg1 (jsonb)\nSELECT $1 AS v".to_owned(), json!({"arg1": {"k":1}}), json!([{"v": {"k":1}}])),

        // === Numbers: implicit/explicit casts to text ===
        ("Number/CAST AS text",    "-- $1 arg1\nSELECT CAST($1 AS text) AS v".to_owned(), json!({"arg1": 42}), json!([{"v": "42"}])),
        ("Number/inline ::text",   "-- $1 arg1\nSELECT $1::text AS v".to_owned(), json!({"arg1": 42}), json!([{"v": "42"}])),
        ("Float/CAST AS text",     "-- $1 arg1\nSELECT CAST($1 AS text) AS v".to_owned(), json!({"arg1": 3.14}), json!([{"v": "3.14"}])),
        ("Negative/CAST AS int8",  "-- $1 arg1\nSELECT CAST($1 AS int8) AS v".to_owned(), json!({"arg1": -1}), json!([{"v": -1}])),

        // === Strings parsed into typed targets ===
        ("String '42' as int",     "-- $1 arg1\nSELECT $1::int AS v".to_owned(), json!({"arg1": "42"}), json!([{"v": 42}])),
        ("String '42' as bigint",  "-- $1 arg1\nSELECT $1::bigint AS v".to_owned(), json!({"arg1": "42"}), json!([{"v": 42}])),
        ("String '1.5' as real",   "-- $1 arg1\nSELECT $1::real AS v".to_owned(), json!({"arg1": "1.5"}), json!([{"v": 1.5}])),
        ("String uuid",            "-- $1 arg1\nSELECT $1::uuid AS v".to_owned(), json!({"arg1": "550e8400-e29b-41d4-a716-446655440000"}), json!([{"v": "550e8400-e29b-41d4-a716-446655440000"}])),

        // === NULL handling for every type ===
        ("Null/bool",      "-- $1 arg1\nSELECT CAST($1 AS bool) AS v".to_owned(),      json!({"arg1": null}), json!([{"v": null}])),
        ("Null/int",       "-- $1 arg1\nSELECT CAST($1 AS int) AS v".to_owned(),       json!({"arg1": null}), json!([{"v": null}])),
        ("Null/bigint",    "-- $1 arg1\nSELECT CAST($1 AS bigint) AS v".to_owned(),    json!({"arg1": null}), json!([{"v": null}])),
        ("Null/text",      "-- $1 arg1\nSELECT $1::text AS v".to_owned(),              json!({"arg1": null}), json!([{"v": null}])),
        ("Null/jsonb",     "-- $1 arg1\nSELECT CAST($1 AS jsonb) AS v".to_owned(),     json!({"arg1": null}), json!([{"v": null}])),
        ("Null/uuid",      "-- $1 arg1\nSELECT CAST($1 AS uuid) AS v".to_owned(),      json!({"arg1": null}), json!([{"v": null}])),
        ("Null/timestamp", "-- $1 arg1\nSELECT CAST($1 AS timestamp) AS v".to_owned(), json!({"arg1": null}), json!([{"v": null}])),
        ("Null/date",      "-- $1 arg1\nSELECT CAST($1 AS date) AS v".to_owned(),      json!({"arg1": null}), json!([{"v": null}])),

        // === Multi-statement (datatable scripts often DROP/CREATE/INSERT) ===
        (
            "multi-statement: DROP/CREATE/INSERT",
            r#"DROP TABLE IF EXISTS wm_pg_arg_combo_test.tmp_multi;
CREATE TABLE wm_pg_arg_combo_test.tmp_multi (n int, b bool);
-- $1 arg1
-- $2 arg2
INSERT INTO wm_pg_arg_combo_test.tmp_multi VALUES ($1::int, $2::bool) RETURNING *"#.to_owned(),
            json!({"arg1": 10, "arg2": true}),
            json!([{"n": 10, "b": true}]),
        ),

        // === Same arg used in multiple positions (parser reorders) ===
        (
            "same arg twice",
            "-- $1 arg1\nSELECT $1::int + $1::int AS v".to_owned(),
            json!({"arg1": 5}),
            json!([{"v": 10}]),
        ),

        // === Custom enum (unrecognised arg_t → prepare fallback path) ===
        // The unrecognised-arg_t fallback works when the user formats the
        // value as the enum's text representation themselves, so the binding
        // never has to encode a Rust String *as* an enum (which the
        // tokio-postgres `ToSql` impls don't support):
        (
            "custom enum: text representation cast in SQL",
            r#"-- $1 arg1
INSERT INTO wm_pg_arg_combo_test.enumtbl
VALUES (CAST($1::text AS wm_pg_arg_combo_test.color))
RETURNING c::text AS c"#
                .to_owned(),
            json!({"arg1": "green"}),
            json!([{"c": "green"}]),
        ),

        // === Sparse positional placeholders ($5, $50) ===
        // The pre-fix `String::replace($5 → $1)` chain mangled `$50` into
        // `$10`, breaking sparse-index queries. The regex-based renumbering
        // handles them as distinct units.
        (
            "sparse $5 / $50 renumbering",
            "-- $5 arg5\n-- $50 arg50\nSELECT $5::int AS a, $50::int AS b".to_owned(),
            json!({"arg5": 5, "arg50": 50}),
            json!([{"a": 5, "b": 50}]),
        ),
        (
            "sparse $5 / $50 reversed in SQL",
            "-- $5 arg5\n-- $50 arg50\nSELECT $50::int AS a, $5::int AS b".to_owned(),
            json!({"arg5": 5, "arg50": 50}),
            json!([{"a": 50, "b": 5}]),
        ),
        (
            "sparse same arg used twice + sparse",
            "-- $5 arg5\n-- $50 arg50\nSELECT $5::int + $5::int AS a, $50::int AS b".to_owned(),
            json!({"arg5": 7, "arg50": 50}),
            json!([{"a": 14, "b": 50}]),
        ),

        // === Explicit (text) decl + non-string value: should coerce ===
        // Without the otyp_inferred flag, the executor would bind the value's
        // natural type (INT8/BOOL) and the WHERE comparison `text = int8` /
        // `text = bool` would fail with "operator does not exist". With the
        // flag, the parser tells the executor "user committed to text" and
        // the value is JSON-stringified so `text = text` works.
        (
            "decl (text) + Number used in WHERE text comparison",
            r#"-- $1 arg1 (text)
SELECT name FROM (VALUES ('42'::text)) AS t(name) WHERE name = $1"#
                .to_owned(),
            json!({"arg1": 42}),
            json!([{"name": "42"}]),
        ),
        (
            "decl (text) + Bool used in WHERE text comparison",
            r#"-- $1 arg1 (text)
SELECT name FROM (VALUES ('true'::text)) AS t(name) WHERE name = $1"#
                .to_owned(),
            json!({"arg1": true}),
            json!([{"name": "true"}]),
        ),
        (
            "decl (varchar) + Number used in WHERE",
            r#"-- $1 arg1 (varchar)
SELECT name FROM (VALUES ('99'::varchar)) AS t(name) WHERE name = $1"#
                .to_owned(),
            json!({"arg1": 99}),
            json!([{"name": "99"}]),
        ),

        // === Bare $N (parser-default text) + non-string value: bind native ===
        // The user wrote no annotation — we bind the value's natural type so
        // it works against whatever column the SQL eventually targets.
        (
            "bare $1 + Bool into bool col",
            "-- $1 arg1\nSELECT $1 = true AS v".to_owned(),
            json!({"arg1": true}),
            json!([{"v": true}]),
        ),

        // === Custom enum (Kind::Enum) — round-trip via AnyTextValue ===
        // Pre-fix this failed at the encoder ("cannot convert String → color")
        // because vanilla tokio_postgres' ToSql/FromSql for String reject
        // Kind::Enum. The wrapper accepts enum kinds in both directions.
        (
            "enum: explicit ::wm_pg_arg_combo_test.color cast",
            r#"-- $1 arg1
INSERT INTO wm_pg_arg_combo_test.enumtbl
VALUES ($1::wm_pg_arg_combo_test.color) RETURNING c"#
                .to_owned(),
            json!({"arg1": "blue"}),
            json!([{"c": "blue"}]),
        ),
        (
            "enum: SELECT a literal value cast to enum",
            "-- $1 arg1\nSELECT $1::wm_pg_arg_combo_test.color AS c".to_owned(),
            json!({"arg1": "red"}),
            json!([{"c": "red"}]),
        ),

        // === Extended String→numeric/real/double/oid/bool arms (#10) ===
        (
            "String '3.14' → numeric",
            "-- $1 arg1\nSELECT $1::numeric AS v".to_owned(),
            json!({"arg1": "3.14"}),
            json!([{"v": 3.14}]),
        ),
        (
            "String '1.5' → real",
            "-- $1 arg1\nSELECT $1::real AS v".to_owned(),
            json!({"arg1": "1.5"}),
            json!([{"v": 1.5}]),
        ),
        (
            "String '2.5' → double",
            "-- $1 arg1\nSELECT $1::double precision AS v".to_owned(),
            json!({"arg1": "2.5"}),
            json!([{"v": 2.5}]),
        ),
        (
            "String 'true' → bool",
            "-- $1 arg1\nSELECT $1::bool AS v".to_owned(),
            json!({"arg1": "true"}),
            json!([{"v": true}]),
        ),
        (
            "String 't' → bool",
            "-- $1 arg1\nSELECT $1::bool AS v".to_owned(),
            json!({"arg1": "t"}),
            json!([{"v": true}]),
        ),
        (
            "String '0' → bool false",
            "-- $1 arg1\nSELECT $1::bool AS v".to_owned(),
            json!({"arg1": "0"}),
            json!([{"v": false}]),
        ),
        (
            "String '42' → oid",
            "-- $1 arg1\nSELECT $1::oid AS v".to_owned(),
            json!({"arg1": "42"}),
            json!([{"v": 42}]),
        ),

        // === String literals containing $N must NOT be renumbered ===
        // Sparse positional args force a rewrite pass; the literal
        // `'price: $5'` and the comment `-- mention $5` must survive intact.
        (
            "renumber must skip $N inside string literal",
            r#"-- $5 arg5
-- $50 arg50
SELECT 'price: $5' AS lbl, $5::int + $50::int AS sum"#
                .to_owned(),
            json!({"arg5": 1, "arg50": 2}),
            json!([{"lbl": "price: $5", "sum": 3}]),
        ),

        // === Multi-word PG type names with [] array suffix ===
        // Pre-fix: `transform_types_with_spaces` returned a `&str` alias
        // ("double" / "varchar" / "timestamptz" / …) and dropped the trailing
        // `[]`, so the dispatch routed `Value::Array` through `Type::JSONB`
        // and the server failed with "cannot cast type jsonb to <T>[]".
        (
            "multi-word array: double precision[]",
            "-- $1 a\nSELECT $1::double precision[] AS v".to_owned(),
            json!({"a": [1.5, 2.5]}),
            json!([{"v": [1.5, 2.5]}]),
        ),
        (
            "multi-word array: character varying[]",
            "-- $1 a\nSELECT $1::character varying[] AS v".to_owned(),
            json!({"a": ["x", "y"]}),
            json!([{"v": ["x", "y"]}]),
        ),
        (
            "multi-word array: timestamp without time zone[]",
            "-- $1 a\nSELECT $1::timestamp without time zone[] AS v".to_owned(),
            json!({"a": ["2024-01-15T10:30:00"]}),
            json!([{"v": ["2024-01-15T10:30:00"]}]),
        ),

        // === Stringified primitives in array args ===
        // Mirror the scalar `Value::String → <numeric type>` arms so values
        // sent as e.g. `["1.5", "2.5"]` for `numeric[]` (typical for bulk-
        // loading via `unnest` or BigInt-stringified arrays) round-trip
        // instead of erroring with "Mixed types in array".
        (
            "numeric[] from stringified decimals",
            "-- $1 a\nSELECT $1::numeric[] AS v".to_owned(),
            json!({"a": ["1.5", "2.5"]}),
            json!([{"v": [1.5, 2.5]}]),
        ),
        (
            "int[] from stringified ints",
            "-- $1 a\nSELECT $1::int[] AS v".to_owned(),
            json!({"a": ["1", "2", "3"]}),
            json!([{"v": [1, 2, 3]}]),
        ),
        (
            "bool[] from stringified bools",
            "-- $1 a\nSELECT $1::bool[] AS v".to_owned(),
            json!({"a": ["true", "f", "yes"]}),
            json!([{"v": [true, false, true]}]),
        ),
    ];

    let mut ids = vec![setup_id];
    for (_, content, args, _) in &cases {
        let mut job = make_pg_job(content.clone());
        for (k, v) in args.as_object().unwrap() {
            job = job.arg(k, v.clone());
        }
        ids.push(job.push(&db).await);
    }
    run_on_one_worker(&db, port, &ids).await;

    completed_job(setup_id, &db)
        .await
        .json_result()
        .expect("setup: no json result");
    for ((name, _, _, expected), id) in cases.into_iter().zip(&ids[1..]) {
        let result = completed_job(*id, &db)
            .await
            .json_result()
            .unwrap_or_else(|| panic!("case '{name}': no json result"));
        assert_eq!(result, expected, "case '{name}' mismatch");
    }

    Ok(())
}

/// Runs the already pushed `ids` on a single worker and returns once all completed. One worker
/// takes them one at a time in push order, so a setup job pushed first runs before the rest,
/// and they all share the process-wide PG connection cache as consecutive jobs would.
async fn run_on_one_worker(db: &Pool<Postgres>, port: u16, ids: &[Uuid]) {
    use futures::StreamExt;
    use windmill_common::worker::Connection;

    let mut listener = listen_for_completed_jobs(db).await;
    let mut remaining = ids
        .iter()
        .copied()
        .collect::<std::collections::HashSet<_>>();
    in_test_worker(
        Connection::Sql(db.clone()),
        async {
            while !remaining.is_empty() {
                if let Some(id) = listener.next().await {
                    remaining.remove(&id);
                }
            }
        },
        port,
    )
    .await;
}

/// Pooler-safety regression test for #8988: when every arg has a resolvable
/// otyp (the common SDK case), the dispatch must use unnamed prepared
/// statements (`query_typed_raw`) and *must not* leak named statements
/// (`s0, s1, ...`) on the cached connection. Behind a transaction-mode pooler
/// (PgBouncer / Supabase pooler / RDS Proxy), accumulated names get dropped
/// when the prepare and execute land on different backend connections, which
/// is what produced the original "prepared statement \"sN\" does not exist"
/// errors.
#[sqlx::test(fixtures("base"))]
#[serial(pg_cache)]
async fn test_postgresql_no_named_statements_after_typed_args(
    db: Pool<Postgres>,
) -> anyhow::Result<()> {
    use windmill_worker::pg_executor::clear_pg_cache;

    initialize_tracing().await;
    clear_pg_cache().await;

    let server = ApiServer::start(db.clone()).await?;
    let port = server.addr.port();

    let db_arg = json!({"host": "localhost", "port": 5432, "dbname": "windmill", "user": "postgres", "password": "changeme"});

    let make_pg_job = |content: String| {
        RunJob::from(JobPayload::Code(RawCode {
            hash: None,
            content,
            path: None,
            lock: None,
            language: ScriptLang::Postgresql,
            cache_ttl: None,
            cache_ignore_s3_path: None,
            dedicated_worker: None,
            concurrency_settings: windmill_common::runnable_settings::ConcurrencySettings::default(
            )
            .into(),
            debouncing_settings: windmill_common::runnable_settings::DebouncingSettings::default(),
            modules: None,
            tag: None,
        }))
        .arg("database", db_arg.clone())
    };

    // Run several SDK-shape queries (parameterised, all args resolvable) on the
    // same cached connection. None of them should land in `pg_prepared_statements`.
    for i in 0..5 {
        let result = make_pg_job(format!(
            "-- $1 arg1\n-- $2 arg2\nSELECT $1::BIGINT AS a, $2::TEXT AS b, {} AS i;",
            i
        ))
        .arg("arg1", json!(i))
        .arg("arg2", json!(format!("v{i}")))
        .run_until_complete(&db, false, port)
        .await
        .json_result()
        .unwrap();
        assert_eq!(
            result,
            json!([{"a": i, "b": format!("v{i}"), "i": i}]),
            "iteration {i}"
        );
    }

    // Use the *same* connection (cached one) to peek at pg_prepared_statements.
    // Anything matching the tokio-postgres "s\d+" naming would mean the
    // pooler-unsafe `prepare + query_raw` path was taken.
    let probe = make_pg_job(
        "SELECT count(*)::int AS n FROM pg_prepared_statements WHERE name ~ '^s[0-9]+$'".to_owned(),
    )
    .run_until_complete(&db, false, port)
    .await
    .json_result()
    .unwrap();
    let n = probe[0]["n"].as_i64().unwrap_or(-1);
    assert_eq!(
        n, 0,
        "expected no leaked named prepared statements, found {n}"
    );

    Ok(())
}

/// Exercise the `prepare + query_raw` fallback path. The dispatch takes this
/// path when `otyp_to_pg_type` doesn't recognise the parser-derived arg_t —
/// typical for custom enums, domains, and extension types.
///
/// Vanilla `tokio_postgres`'s `ToSql for String` doesn't actually accept
/// `Kind::Enum` / `Kind::Domain`, so an end-to-end happy-path test of an
/// arbitrary custom type isn't possible without `postgres-derive`. What we
/// CAN lock in here is *which dispatch path runs*: when the arg_t is
/// unrecognised, the prepare path must be taken (the server resolves the
/// param type from the cast and the binding then errors at the encoder).
/// If a regression accidentally routes unrecognised types through
/// `query_typed_raw`, the failure mode flips: instead of "cannot convert
/// `String` to `<custom_type>`" we'd see "cannot convert `String` to
/// `text`" (because we'd assert TEXT). The error-text check below catches
/// that flip.
#[sqlx::test(fixtures("base"))]
#[serial(pg_cache)]
async fn test_postgresql_prepare_fallback_for_unrecognised_arg_t(
    db: Pool<Postgres>,
) -> anyhow::Result<()> {
    use windmill_worker::pg_executor::clear_pg_cache;

    initialize_tracing().await;
    clear_pg_cache().await;

    let server = ApiServer::start(db.clone()).await?;
    let port = server.addr.port();

    let db_arg = json!({"host": "localhost", "port": 5432, "dbname": "windmill", "user": "postgres", "password": "changeme"});

    let make_pg_job = |content: String| {
        RunJob::from(JobPayload::Code(RawCode {
            hash: None,
            content,
            path: None,
            lock: None,
            language: ScriptLang::Postgresql,
            cache_ttl: None,
            cache_ignore_s3_path: None,
            dedicated_worker: None,
            concurrency_settings: windmill_common::runnable_settings::ConcurrencySettings::default(
            )
            .into(),
            debouncing_settings: windmill_common::runnable_settings::DebouncingSettings::default(),
            modules: None,
            tag: None,
        }))
        .arg("database", db_arg.clone())
    };

    // Set up a custom enum in a dedicated schema so the test is self-contained.
    let setup = r#"
DROP SCHEMA IF EXISTS fallback_test CASCADE;
CREATE SCHEMA fallback_test;
CREATE TYPE fallback_test.color AS ENUM ('red', 'green', 'blue');
"#;
    make_pg_job(setup.to_owned())
        .run_until_complete(&db, false, port)
        .await
        .json_result()
        .unwrap();

    // Inline cast `::fallback_test.color` — the parser only captures
    // `fallback_test` (regex stops at the dot), which otyp_to_pg_type won't
    // recognise. Dispatch must take the prepare fallback path.
    //
    // Thanks to the AnyTextValue ToSql/FromSql wrapper, this case now
    // round-trips end-to-end (the wrapper accepts Kind::Enum on both
    // directions). Pre-fix, vanilla tokio_postgres rejected String → color
    // and the user had to write `CAST($1::text AS color)` as a workaround.
    let result = make_pg_job("-- $1 arg1\nSELECT $1::fallback_test.color AS c".to_owned())
        .arg("arg1", json!("red"))
        .run_until_complete(&db, false, port)
        .await
        .json_result()
        .unwrap();
    assert_eq!(result, json!([{"c": "red"}]));

    // Reading enum columns also goes through AnyTextValue's FromSql impl on
    // the result side, so the value comes back as a JSON string.
    let result = make_pg_job(
        r#"-- $1 arg1
SELECT $1::fallback_test.color AS c1,
       'green'::fallback_test.color AS c2"#
            .to_owned(),
    )
    .arg("arg1", json!("blue"))
    .run_until_complete(&db, false, port)
    .await
    .json_result()
    .unwrap();
    assert_eq!(result, json!([{"c1": "blue", "c2": "green"}]));

    Ok(())
}

/// Regression: custom enum / domain queries must not error with `prepared
/// statement "sN" does not exist` when run on a cached connection.
///
/// Root cause: when we used `DISCARD ALL` to reset the cached connection
/// between jobs, the included `DEALLOCATE ALL` deallocated *every* prepared
/// statement server-side — including the typeinfo statements that
/// tokio_postgres caches per-client to resolve custom-type Oids. The Rust
/// client still held `Statement` objects whose names the server had
/// forgotten, so the next custom-type query failed.
///
/// Fix: switched the cached-connection probe to `RESET ALL; UNLISTEN *;
/// CLOSE ALL;` which covers windmill's session-isolation needs (GUC reset,
/// listen channels, open cursors) without nuking the prepared-statement
/// cache. This test runs the failing pattern (enum query → domain query on
/// the same cached connection, several times) to lock the behaviour in.
#[sqlx::test(fixtures("base"))]
#[serial(pg_cache)]
async fn test_postgresql_custom_types_on_cached_connection(
    db: Pool<Postgres>,
) -> anyhow::Result<()> {
    use windmill_worker::pg_executor::clear_pg_cache;

    initialize_tracing().await;
    clear_pg_cache().await;

    let server = ApiServer::start(db.clone()).await?;
    let port = server.addr.port();

    let db_arg = json!({"host": "localhost", "port": 5432, "dbname": "windmill", "user": "postgres", "password": "changeme"});

    let make_pg_job = |content: String| {
        RunJob::from(JobPayload::Code(RawCode {
            hash: None,
            content,
            path: None,
            lock: None,
            language: ScriptLang::Postgresql,
            cache_ttl: None,
            cache_ignore_s3_path: None,
            dedicated_worker: None,
            concurrency_settings: windmill_common::runnable_settings::ConcurrencySettings::default(
            )
            .into(),
            debouncing_settings: windmill_common::runnable_settings::DebouncingSettings::default(),
            modules: None,
            tag: None,
        }))
        .arg("database", db_arg.clone())
    };

    // Set up custom enum + domain types in a dedicated schema (avoid the
    // `pg_*` reserved prefix for user schemas).
    let setup = r#"
DROP SCHEMA IF EXISTS wm_pg_cached_test CASCADE;
CREATE SCHEMA wm_pg_cached_test;
CREATE TYPE wm_pg_cached_test.color AS ENUM ('red', 'green', 'blue');
CREATE DOMAIN wm_pg_cached_test.short_name AS TEXT CHECK (length(VALUE) BETWEEN 1 AND 10);
"#;
    let setup_id = make_pg_job(setup.to_owned()).push(&db).await;

    // Run a long alternating sequence of enum + domain queries on the same
    // cached connection. Each query goes through the prepare-fallback path
    // (otyp_to_pg_type doesn't recognise these custom-type names) and needs
    // tokio_postgres' typeinfo cache to resolve the Oids server-side. Pre-fix
    // this would fail intermittently with `prepared statement "sN" does not
    // exist` after the first cached-conn reuse.
    let mut pairs = Vec::with_capacity(10);
    for i in 0..10 {
        let enum_id = make_pg_job("-- $1 arg1\nSELECT $1::wm_pg_cached_test.color AS c".to_owned())
            .arg("arg1", json!(if i % 2 == 0 { "red" } else { "blue" }))
            .push(&db)
            .await;
        let domain_id =
            make_pg_job("-- $1 arg1\nSELECT $1::wm_pg_cached_test.short_name AS s".to_owned())
                .arg("arg1", json!(format!("v{i}")))
                .push(&db)
                .await;
        pairs.push((enum_id, domain_id));
    }
    let mut ids = vec![setup_id];
    ids.extend(pairs.iter().flat_map(|(e, d)| [*e, *d]));
    run_on_one_worker(&db, port, &ids).await;

    completed_job(setup_id, &db)
        .await
        .json_result()
        .expect("setup: no json result");
    for (i, (enum_id, domain_id)) in pairs.into_iter().enumerate() {
        let r = completed_job(enum_id, &db).await;
        assert!(
            r.success,
            "iter {i} enum query failed (was the DISCARD ALL bug); result: {:?}",
            r.result
        );

        let r = completed_job(domain_id, &db).await;
        assert!(
            r.success,
            "iter {i} domain query failed (was the DISCARD ALL bug); result: {:?}",
            r.result
        );
    }

    Ok(())
}

/// Security regression: a previous job that did `SET ROLE` or `SET SESSION
/// AUTHORIZATION` to a different role must not leak that role into the next
/// job that reuses the cached connection.
///
/// This is the case `RESET ALL` alone does *not* cover — neither SET ROLE
/// nor SET SESSION AUTHORIZATION are GUC parameters, so they survive
/// `RESET ALL`. We rely on `RESET SESSION AUTHORIZATION` (which subsumes
/// `RESET ROLE`) explicitly being part of the cached-connection probe.
///
/// The pre-existing `test_postgresql_single_worker_session_isolation` test
/// only did `SET ROLE postgres` (the connecting user), so the leak was
/// invisible — this test catches it by switching to a *different* role.
#[sqlx::test(fixtures("base"))]
#[serial(pg_cache)]
async fn test_postgresql_set_role_does_not_leak_across_cached_connection(
    db: Pool<Postgres>,
) -> anyhow::Result<()> {
    use windmill_worker::pg_executor::clear_pg_cache;

    initialize_tracing().await;
    clear_pg_cache().await;

    let server = ApiServer::start(db.clone()).await?;
    let port = server.addr.port();

    let db_arg = json!({"host": "localhost", "port": 5432, "dbname": "windmill", "user": "postgres", "password": "changeme"});

    let make_pg_job = |content: String| {
        RunJob::from(JobPayload::Code(RawCode {
            hash: None,
            content,
            path: None,
            lock: None,
            language: ScriptLang::Postgresql,
            cache_ttl: None,
            cache_ignore_s3_path: None,
            dedicated_worker: None,
            concurrency_settings: windmill_common::runnable_settings::ConcurrencySettings::default(
            )
            .into(),
            debouncing_settings: windmill_common::runnable_settings::DebouncingSettings::default(),
            modules: None,
            tag: None,
        }))
        .arg("database", db_arg.clone())
    };

    // Create a non-postgres role to switch to. Idempotent so the test survives
    // re-runs against the same DB.
    make_pg_job(
        "DO $$ BEGIN \
           IF NOT EXISTS (SELECT FROM pg_roles WHERE rolname = 'wm_isolation_test_role') THEN \
             CREATE ROLE wm_isolation_test_role; \
           END IF; \
         END $$"
            .to_owned(),
    )
    .run_until_complete(&db, false, port)
    .await
    .json_result()
    .unwrap();

    // Job 1: SET ROLE to a different role.
    let r1 = make_pg_job(
        "SET ROLE wm_isolation_test_role; SELECT current_user AS cu, session_user AS su".to_owned(),
    )
    .run_until_complete(&db, false, port)
    .await
    .json_result()
    .unwrap();
    assert_eq!(r1[0]["cu"], "wm_isolation_test_role");
    assert_eq!(r1[0]["su"], "postgres");

    // Job 2 (cached connection reuse): role MUST be back to the connecting
    // user. Pre-fix with `RESET ALL` alone, this would still see
    // `wm_isolation_test_role` because RESET ALL doesn't cover SET ROLE.
    let r2 = make_pg_job("SELECT current_user AS cu, session_user AS su".to_owned())
        .run_until_complete(&db, false, port)
        .await
        .json_result()
        .unwrap();
    assert_eq!(
        r2[0]["cu"], "postgres",
        "SET ROLE leaked across cached connection: current_user is {}",
        r2[0]["cu"]
    );

    // Job 3: SET SESSION AUTHORIZATION (changes both current_user and
    // session_user — RESET ALL does NOT touch this either).
    let r3 = make_pg_job(
        "SET SESSION AUTHORIZATION wm_isolation_test_role; \
         SELECT current_user AS cu, session_user AS su"
            .to_owned(),
    )
    .run_until_complete(&db, false, port)
    .await
    .json_result()
    .unwrap();
    assert_eq!(r3[0]["cu"], "wm_isolation_test_role");
    assert_eq!(r3[0]["su"], "wm_isolation_test_role");

    // Job 4 (cached): both must be restored to the connecting user.
    let r4 = make_pg_job("SELECT current_user AS cu, session_user AS su".to_owned())
        .run_until_complete(&db, false, port)
        .await
        .json_result()
        .unwrap();
    assert_eq!(
        r4[0]["cu"], "postgres",
        "SET SESSION AUTHORIZATION leaked across cached connection: current_user is {}",
        r4[0]["cu"]
    );
    assert_eq!(
        r4[0]["su"], "postgres",
        "SET SESSION AUTHORIZATION leaked across cached connection: session_user is {}",
        r4[0]["su"]
    );

    Ok(())
}

#[cfg(feature = "mysql")]
#[sqlx::test(fixtures("base"))]
async fn test_mysql_job(db: Pool<Postgres>) -> anyhow::Result<()> {
    initialize_tracing().await;
    let server = ApiServer::start(db.clone()).await?;
    let port = server.addr.port();

    let content = r#"
-- ? name (varchar)
SELECT ? AS result;
"#
    .to_owned();

    let result = RunJob::from(JobPayload::Code(RawCode {
        hash: None,
        content,
        path: None,
        lock: None,
        language: ScriptLang::Mysql,
        cache_ttl: None,
        cache_ignore_s3_path: None,
        dedicated_worker: None,
        concurrency_settings: windmill_common::runnable_settings::ConcurrencySettings::default()
            .into(),
        debouncing_settings: windmill_common::runnable_settings::DebouncingSettings::default(),
        modules: None,
        tag: None,
    }))
    .arg("name", json!("world"))
    .arg(
        "database",
        json!({"host": "localhost", "port": 3306, "user": "root", "password": "changeme", "database": "windmill_test"}),
    )
    .run_until_complete(&db, false, port)
    .await
    .json_result()
    .unwrap();

    assert_eq!(result, json!([{"result": "world"}]));
    Ok(())
}

#[sqlx::test(fixtures("base"))]
async fn test_bunnative_job(db: Pool<Postgres>) -> anyhow::Result<()> {
    initialize_tracing().await;
    let server = ApiServer::start(db.clone()).await?;
    let port = server.addr.port();

    let content = r#"
export async function main(name: string): Promise<string> {
    return `hello ${name}`;
}
        "#
    .to_owned();

    let result = RunJob::from(JobPayload::Code(RawCode {
        hash: None,
        content,
        path: None,
        lock: None,
        language: ScriptLang::Bunnative,
        cache_ttl: None,
        cache_ignore_s3_path: None,
        dedicated_worker: None,
        concurrency_settings: windmill_common::runnable_settings::ConcurrencySettings::default()
            .into(),
        debouncing_settings: windmill_common::runnable_settings::DebouncingSettings::default(),
        modules: None,
        tag: None,
    }))
    .arg("name", json!("world"))
    .run_until_complete(&db, false, port)
    .await
    .json_result()
    .unwrap();

    assert_eq!(result, serde_json::json!("hello world"));
    Ok(())
}

#[sqlx::test(fixtures("base"))]
async fn test_powershell_job(db: Pool<Postgres>) -> anyhow::Result<()> {
    initialize_tracing().await;
    let server = ApiServer::start(db.clone()).await?;
    let port = server.addr.port();

    let content = r#"
param($msg)
Write-Output "hello $msg"
"#
    .to_owned();

    let job = RunJob::from(JobPayload::Code(RawCode {
        hash: None,
        content,
        path: None,
        lock: None,
        language: ScriptLang::Powershell,
        cache_ttl: None,
        cache_ignore_s3_path: None,
        dedicated_worker: None,
        concurrency_settings: windmill_common::runnable_settings::ConcurrencySettings::default()
            .into(),
        debouncing_settings: windmill_common::runnable_settings::DebouncingSettings::default(),
        modules: None,
        tag: None,
    }))
    .arg("msg", json!("world"))
    .run_until_complete(&db, false, port)
    .await;
    assert_eq!(job.json_result(), Some(json!("hello world")));
    Ok(())
}

#[sqlx::test(fixtures("base"))]
async fn test_powershell_param_block_with_attributes(db: Pool<Postgres>) -> anyhow::Result<()> {
    initialize_tracing().await;
    let server = ApiServer::start(db.clone()).await?;
    let port = server.addr.port();

    let content = r#"
param(
    [Parameter(Mandatory=$true)]
    [string]$Name,
    [int]$Count = 3
)
Write-Output "$Name-$Count"
"#
    .to_owned();

    let job = RunJob::from(JobPayload::Code(RawCode {
        hash: None,
        content,
        path: None,
        lock: None,
        language: ScriptLang::Powershell,
        cache_ttl: None,
        cache_ignore_s3_path: None,
        dedicated_worker: None,
        concurrency_settings: windmill_common::runnable_settings::ConcurrencySettings::default()
            .into(),
        debouncing_settings: windmill_common::runnable_settings::DebouncingSettings::default(),
        modules: None,
        tag: None,
    }))
    .arg("Name", json!("test"))
    .arg("Count", json!(7))
    .run_until_complete(&db, false, port)
    .await;
    assert_eq!(job.json_result(), Some(json!("test-7")));
    Ok(())
}

#[sqlx::test(fixtures("base"))]
async fn test_powershell_error_caught(db: Pool<Postgres>) -> anyhow::Result<()> {
    initialize_tracing().await;
    let server = ApiServer::start(db.clone()).await?;
    let port = server.addr.port();

    // Script with param block that throws an error — verifies the catch block works
    let content = r#"
param($x)
throw "intentional error"
"#
    .to_owned();

    let job = RunJob::from(JobPayload::Code(RawCode {
        hash: None,
        content,
        path: None,
        lock: None,
        language: ScriptLang::Powershell,
        cache_ttl: None,
        cache_ignore_s3_path: None,
        dedicated_worker: None,
        concurrency_settings: windmill_common::runnable_settings::ConcurrencySettings::default()
            .into(),
        debouncing_settings: windmill_common::runnable_settings::DebouncingSettings::default(),
        modules: None,
        tag: None,
    }))
    .arg("x", json!(1))
    .run_until_complete(&db, false, port)
    .await;
    assert!(!job.success, "job should fail on thrown error");
    let result_str = serde_json::to_string(&job.result).unwrap_or_default();
    assert!(
        result_str.contains("An error occurred:"),
        "catch block should output 'An error occurred:', got: {result_str}"
    );
    assert!(
        result_str.contains("intentional error"),
        "catch block should output the error message, got: {result_str}"
    );
    // Verify the catch block doesn't leak "Write-Output" as literal text
    // (regression from the old broken line continuation in strict_termination_end)
    let after_marker = result_str.split("An error occurred:").nth(1).unwrap_or("");
    assert!(
        !after_marker.starts_with("\\nWrite-Output"),
        "catch block should not output literal 'Write-Output' text, got: {result_str}"
    );
    Ok(())
}

#[cfg(feature = "php")]
#[sqlx::test(fixtures("base"))]
async fn test_php_job(db: Pool<Postgres>) -> anyhow::Result<()> {
    initialize_tracing().await;
    let server = ApiServer::start(db.clone()).await?;
    let port = server.addr.port();

    let content = r#"// schema_validation
<?php

function main(string $name, string $prefix = "hello "): string {
    return $prefix . $name;
}
"#
    .to_owned();

    let code = RawCode {
        hash: None,
        content,
        path: None,
        lock: None,
        language: ScriptLang::Php,
        cache_ttl: None,
        cache_ignore_s3_path: None,
        dedicated_worker: None,
        concurrency_settings: windmill_common::runnable_settings::ConcurrencySettings::default()
            .into(),
        debouncing_settings: windmill_common::runnable_settings::DebouncingSettings::default(),
        modules: None,
        tag: None,
    };
    let completed = RunJob::from(JobPayload::Code(code.clone()))
        .arg("name", json!("world"))
        .run_until_complete(&db, false, port)
        .await;

    assert!(completed.success, "{:?}", completed.result);
    assert_eq!(
        completed.json_result().unwrap(),
        serde_json::json!("hello world")
    );

    let invalid = RunJob::from(JobPayload::Code(code))
        .arg("name", json!(42))
        .run_until_complete(&db, false, port)
        .await;
    // PHP coerces numbers to strings; rejection proves inferred validation ran.
    assert!(!invalid.success, "{:?}", invalid.result);
    assert!(invalid.json_result().unwrap()["error"]["message"]
        .as_str()
        .unwrap()
        .contains("Argument `name` should be a string"));
    Ok(())
}

#[cfg(feature = "ruby")]
#[sqlx::test(fixtures("base"))]
async fn test_ruby_job(db: Pool<Postgres>) -> anyhow::Result<()> {
    initialize_tracing().await;
    let server = ApiServer::start(db.clone()).await?;
    let port = server.addr.port();

    let content = r#"
def main(name)
  "hello #{name}"
end
"#
    .to_owned();

    let result = RunJob::from(JobPayload::Code(RawCode {
        hash: None,
        content,
        path: None,
        lock: None,
        language: ScriptLang::Ruby,
        cache_ttl: None,
        cache_ignore_s3_path: None,
        dedicated_worker: None,
        concurrency_settings: windmill_common::runnable_settings::ConcurrencySettings::default()
            .into(),
        debouncing_settings: windmill_common::runnable_settings::DebouncingSettings::default(),
        modules: None,
        tag: None,
    }))
    .arg("name", json!("world"))
    .run_until_complete(&db, false, port)
    .await
    .json_result()
    .unwrap();

    assert_eq!(result, serde_json::json!("hello world"));
    Ok(())
}

#[sqlx::test(fixtures("base"))]
async fn test_bun_job_datetime(db: Pool<Postgres>) -> anyhow::Result<()> {
    initialize_tracing().await;
    let server = ApiServer::start(db.clone()).await?;
    let port = server.addr.port();

    let content = r#"
export async function main(a: Date) {
    return typeof a;
}
        "#
    .to_owned();

    let result = RunJob::from(JobPayload::Code(RawCode {
        hash: None,
        content,
        path: None,
        lock: None,
        language: ScriptLang::Bun,
        cache_ttl: None,
        cache_ignore_s3_path: None,
        dedicated_worker: None,
        concurrency_settings: windmill_common::runnable_settings::ConcurrencySettings::default()
            .into(),
        debouncing_settings: windmill_common::runnable_settings::DebouncingSettings::default(),
        modules: None,
        tag: None,
    }))
    .arg("a", json!("2024-09-24T10:00:00.000Z"))
    .run_until_complete(&db, false, port)
    .await
    .json_result()
    .unwrap();

    assert_eq!(result, serde_json::json!("object"));
    Ok(())
}

#[sqlx::test(fixtures("base"))]
async fn test_deno_job_datetime(db: Pool<Postgres>) -> anyhow::Result<()> {
    initialize_tracing().await;
    let server = ApiServer::start(db.clone()).await?;
    let port = server.addr.port();

    let content = r#"
export async function main(a: Date) {
    return typeof a;
}
        "#
    .to_owned();

    let result = RunJob::from(JobPayload::Code(RawCode {
        hash: None,
        content,
        path: None,
        lock: None,
        language: ScriptLang::Deno,
        cache_ttl: None,
        cache_ignore_s3_path: None,
        dedicated_worker: None,
        concurrency_settings: windmill_common::runnable_settings::ConcurrencySettings::default()
            .into(),
        debouncing_settings: windmill_common::runnable_settings::DebouncingSettings::default(),
        modules: None,
        tag: None,
    }))
    .arg("a", json!("2024-09-24T10:00:00.000Z"))
    .run_until_complete(&db, false, port)
    .await
    .json_result()
    .unwrap();

    assert_eq!(result, serde_json::json!("object"));
    Ok(())
}

/// Test that full .npmrc content works for deno jobs with private registries.
/// Requires:
/// - `TEST_NPMRC` environment variable set to the full .npmrc content
#[cfg(feature = "private_registry_test")]
#[sqlx::test(fixtures("base"))]
async fn test_deno_job_private_npmrc(db: Pool<Postgres>) -> anyhow::Result<()> {
    use windmill_worker::NPMRC;

    let npmrc_content = std::env::var("TEST_NPMRC")
        .expect("TEST_NPMRC must be set when running private_registry_test");

    initialize_tracing().await;
    let server = ApiServer::start(db.clone()).await?;
    let port = server.addr.port();

    {
        let mut npmrc = NPMRC.write().await;
        *npmrc = Some(npmrc_content.clone());
    }

    let content = r#"
import { greet } from "npm:@windmill-test/private-pkg";

export function main(name: string) {
    return greet(name);
}
"#
    .to_owned();

    let result = RunJob::from(JobPayload::Code(RawCode {
        hash: None,
        content,
        path: None,
        language: ScriptLang::Deno,
        lock: None,
        concurrency_settings: windmill_common::runnable_settings::ConcurrencySettings::default()
            .into(),
        debouncing_settings: windmill_common::runnable_settings::DebouncingSettings::default(),
        cache_ttl: None,
        cache_ignore_s3_path: None,
        dedicated_worker: None,
        modules: None,
        tag: None,
    }))
    .arg("name", json!("World"))
    .run_until_complete(&db, false, port)
    .await
    .json_result()
    .unwrap();

    {
        let mut npmrc = NPMRC.write().await;
        *npmrc = None;
    }

    assert_eq!(
        result,
        serde_json::json!("Hello from private package, World!")
    );
    Ok(())
}

#[cfg(feature = "python")]
#[sqlx::test(fixtures("base"))]
async fn test_python_job_datetime_and_bytes(db: Pool<Postgres>) -> anyhow::Result<()> {
    initialize_tracing().await;
    let server = ApiServer::start(db.clone()).await?;
    let port = server.addr.port();

    let content = r#"
from datetime import datetime
def main(a: datetime, b: bytes):
    return (isinstance(a, datetime), isinstance(b, bytes))
        "#
    .to_owned();

    let result = RunJob::from(JobPayload::Code(RawCode {
        hash: None,
        content,
        path: None,
        lock: None,
        language: ScriptLang::Python3,
        cache_ttl: None,
        cache_ignore_s3_path: None,
        dedicated_worker: None,
        concurrency_settings: windmill_common::runnable_settings::ConcurrencySettings::default()
            .into(),
        debouncing_settings: windmill_common::runnable_settings::DebouncingSettings::default(),
        modules: None,
        tag: None,
    }))
    .arg("a", json!("2024-09-24T10:00:00.000Z"))
    .arg("b", json!("dGVzdA=="))
    .run_until_complete(&db, false, port)
    .await
    .json_result()
    .unwrap();

    assert_eq!(result, serde_json::json!([true, true]));
    Ok(())
}

#[cfg(feature = "deno_core")]
#[sqlx::test(fixtures("base"))]
async fn test_empty_loop_1(db: Pool<Postgres>) -> anyhow::Result<()> {
    initialize_tracing().await;
    let server = ApiServer::start(db.clone()).await?;
    let port = server.addr.port();

    let flow: FlowValue = serde_json::from_value(serde_json::json!({
        "modules": [
            {
                "id": "a",
                "value": {
                    "type": "forloopflow",
                    "iterator": { "type": "static", "value": [] },
                    "modules": [
                        {
                            "value": {
                                "input_transforms": {
                                    "n": {
                                        "type": "javascript",
                                        "expr": "flow_input.iter.value",
                                    },
                                },
                                "type": "rawscript",
                                "language": "python3",
                                "content": "def main(n): return n",
                            },
                        }
                    ],
                },
            },
            {
                "value": {
                    "input_transforms": {
                        "items": {
                            "type": "javascript",
                            "expr": "results.a",
                        },
                    },
                    "type": "rawscript",
                    "language": "python3",
                    "content": "def main(items): return sum(items)",
                },
            },
        ],
    }))
    .unwrap();

    let flow = JobPayload::RawFlow { value: flow, path: None, restarted_from: None };
    let result = run_job_in_new_worker_until_complete(&db, false, flow, port)
        .await
        .json_result()
        .unwrap();

    assert_eq!(result, serde_json::json!(0));
    Ok(())
}

#[cfg(feature = "deno_core")]
#[sqlx::test(fixtures("base"))]
async fn test_invalid_first_step(db: Pool<Postgres>) -> anyhow::Result<()> {
    initialize_tracing().await;
    let server = ApiServer::start(db.clone()).await?;
    let port = server.addr.port();

    let flow: FlowValue = serde_json::from_value(serde_json::json!({
        "modules": [
            {
                "value": {
                    "type": "forloopflow",
                    "iterator": { "type": "javascript", "expr": "flow_input" },
                    "modules": [
                        {
                            "value": {
                                "type": "identity",
                            },
                        }
                    ],
                },
            },
            {
                "value": {
                    "type": "identity",
                },
            },
        ],
    }))
    .unwrap();

    let flow = JobPayload::RawFlow { value: flow, path: None, restarted_from: None };
    let job = run_job_in_new_worker_until_complete(&db, false, flow, port).await;

    assert!(
        serde_json::to_string(&job.json_result().unwrap()).unwrap().contains("Expected an array value in the iterator expression, found: invalid type: map, expected a sequence at line 1 column 0")
    );
    Ok(())
}

#[sqlx::test(fixtures("base"))]
async fn test_empty_loop_2(db: Pool<Postgres>) -> anyhow::Result<()> {
    initialize_tracing().await;
    let server = ApiServer::start(db.clone()).await?;
    let port = server.addr.port();

    let flow: FlowValue = serde_json::from_value(serde_json::json!({
        "modules": [
            {
                "value": {
                    "type": "forloopflow",
                    "iterator": { "type": "static", "value": [] },
                    "modules": [
                        {
                            "value": {
                                "input_transforms": {
                                    "n": {
                                        "type": "javascript",
                                        "expr": "flow_input.iter.value",
                                    },
                                },
                                "type": "rawscript",
                                "language": "python3",
                                "content": "def main(n): return n",
                            },
                        }
                    ],
                },
            },
        ],
    }))
    .unwrap();

    let flow = JobPayload::RawFlow { value: flow, path: None, restarted_from: None };
    let result = run_job_in_new_worker_until_complete(&db, false, flow, port)
        .await
        .json_result()
        .unwrap();

    assert_eq!(result, serde_json::json!([]));
    Ok(())
}

#[cfg(feature = "deno_core")]
#[sqlx::test(fixtures("base"))]
async fn test_step_after_loop(db: Pool<Postgres>) -> anyhow::Result<()> {
    initialize_tracing().await;
    let server = ApiServer::start(db.clone()).await?;
    let port = server.addr.port();
    let flow: FlowValue = serde_json::from_value(serde_json::json!({
        "modules": [
            {
                "id": "a",
                "value": {
                    "type": "forloopflow",
                    "iterator": { "type": "static", "value": [2,3,4] },
                    "modules": [
                        {
                            "value": {
                                "input_transforms": {
                                    "n": {
                                        "type": "javascript",
                                        "expr": "flow_input.iter.value",
                                    },
                                },
                                "type": "rawscript",
                                "language": "python3",
                                "content": "def main(n): return n",
                            } ,
                        }
                    ],
                },
            },
            {
                "value": {
                    "input_transforms": {
                        "items": {
                            "type": "javascript",
                            "expr": "results.a",
                        },
                    },
                    "type": "rawscript",
                    "language": "python3",
                    "content": "def main(items): return sum(items)",
                },
            },
        ],
    }))
    .unwrap();

    let flow = JobPayload::RawFlow { value: flow, path: None, restarted_from: None };
    let result = run_job_in_new_worker_until_complete(&db, false, flow, port)
        .await
        .json_result()
        .unwrap();

    assert_eq!(result, serde_json::json!(9));
    Ok(())
}

fn module_add_item_to_list(i: i32, id: &str) -> serde_json::Value {
    json!({
        "id": format!("id_{}", i.to_string().replace("-", "_")),
        "value": {
            "input_transforms": {
                "array": {
                    "type": "javascript",
                    "expr": format!("results.{id}"),
                },
                "i": {
                    "type": "static",
                    "value": json!(i),
                }
            },
            "type": "rawscript",
            "language": "bun",
            "content": "export function main(array, i){ array.push(i); return array }",
        }
    })
}

fn module_failure() -> serde_json::Value {
    json!({
        "value": {
            "input_transforms": {},
            "type": "rawscript",
            "language": "bun",
            "content": "export function main(){ throw Error('failure') }",
        }
    })
}

#[sqlx::test(fixtures("base"))]
async fn test_branchone_simple(db: Pool<Postgres>) -> anyhow::Result<()> {
    initialize_tracing().await;
    let server = ApiServer::start(db.clone()).await?;
    let port = server.addr.port();

    let flow: FlowValue = serde_json::from_value(json!({
        "modules": [
            {
                "id": "a",
                "value": {
                    "type": "rawscript",
                    "language": "bun",
                    "content": "export function main(){ return [1] }",
                }
            },
            {
                "value": {
                    "branches": [],
                    "default": [module_add_item_to_list(2, "a")],
                    "type": "branchone",
                }
            },
        ],
    }))
    .unwrap();

    let flow = JobPayload::RawFlow { value: flow, path: None, restarted_from: None };
    let result = run_job_in_new_worker_until_complete(&db, false, flow, port)
        .await
        .json_result()
        .unwrap();

    assert_eq!(result, serde_json::json!([1, 2]));
    Ok(())
}

#[cfg(feature = "deno_core")]
#[sqlx::test(fixtures("base"))]
async fn test_branchone_with_cond(db: Pool<Postgres>) -> anyhow::Result<()> {
    initialize_tracing().await;
    let server = ApiServer::start(db.clone()).await?;
    let port = server.addr.port();

    let flow: FlowValue = serde_json::from_value(json!({
        "modules": [
            {
                "id": "a",
                "value": {
                    "type": "rawscript",
                    "language": "bun",
                    "content": "export function main(){ return [1] }",
                }
            },
            {
                "value": {
                    "branches": [{"expr": "results.a[0] == 1", "modules": [module_add_item_to_list(3, "a")]}],
                    "default": [module_add_item_to_list(2, "a")],
                    "type": "branchone",
                }
            },
        ],
    }))
    .unwrap();

    let flow = JobPayload::RawFlow { value: flow, path: None, restarted_from: None };
    let result = run_job_in_new_worker_until_complete(&db, false, flow, port)
        .await
        .json_result()
        .unwrap();

    assert_eq!(result, serde_json::json!([1, 3]));
    Ok(())
}

#[cfg(feature = "deno_core")]
#[sqlx::test(fixtures("base"))]
async fn test_branchall_sequential(db: Pool<Postgres>) -> anyhow::Result<()> {
    initialize_tracing().await;
    let server = ApiServer::start(db.clone()).await?;
    let port = server.addr.port();

    let flow: FlowValue = serde_json::from_value(json!({
        "modules": [
            {
                "id": "a",
                "value": {
                    "type": "rawscript",
                    "language": "bun",
                    "content": "export function main(){ return [1] }",
                }
            },
            {
                "value": {
                    "branches": [
                        {"modules": [module_add_item_to_list(2, "a")]},
                        {"modules": [module_add_item_to_list(3, "a")]}],
                    "type": "branchall",
                    "parallel": true,
                }
            },
        ],
    }))
    .unwrap();

    let flow = JobPayload::RawFlow { value: flow, path: None, restarted_from: None };
    let result = run_job_in_new_worker_until_complete(&db, false, flow, port)
        .await
        .json_result()
        .unwrap();

    assert_eq!(result, serde_json::json!([[1, 2], [1, 3]]));
    Ok(())
}

#[cfg(feature = "deno_core")]
#[sqlx::test(fixtures("base"))]
async fn test_branchall_simple(db: Pool<Postgres>) -> anyhow::Result<()> {
    initialize_tracing().await;
    let server = ApiServer::start(db.clone()).await?;
    let port = server.addr.port();

    let flow: FlowValue = serde_json::from_value(json!({
        "modules": [
            {
                "id": "a",
                "value": {
                    "type": "rawscript",
                    "language": "bun",
                    "content": "export function main(){ return [1] }",
                }
            },
            {
                "value": {
                    "branches": [
                        {"modules": [module_add_item_to_list(2, "a")]},
                        {"modules": [module_add_item_to_list(3, "a")]}],
                    "type": "branchall",
                }
            },
        ],
    }))
    .unwrap();

    let flow = JobPayload::RawFlow { value: flow, path: None, restarted_from: None };
    let result = run_job_in_new_worker_until_complete(&db, false, flow, port)
        .await
        .json_result()
        .unwrap();

    assert_eq!(result, serde_json::json!([[1, 2], [1, 3]]));
    Ok(())
}

#[derive(Deserialize)]
struct ErrorResult {
    error: NamedError,
}

#[derive(Deserialize)]
struct NamedError {
    name: String,
}

#[sqlx::test(fixtures("base"))]
async fn test_branchall_skip_failure(db: Pool<Postgres>) -> anyhow::Result<()> {
    initialize_tracing().await;
    let server = ApiServer::start(db.clone()).await?;
    let port = server.addr.port();

    let flow: FlowValue = serde_json::from_value(json!({
        "modules": [
            {
                "id": "a",
                "value": {
                    "type": "rawscript",
                    "language": "bun",
                    "content": "export function main(){ return [1] }",
                }
            },
            {
                "value": {
                    "branches": [
                        {"modules": [module_failure()], "skip_failure": false},
                        {"modules": [module_add_item_to_list(3, "a")]}],
                    "type": "branchall",
                }
            },
        ],
    }))
    .unwrap();

    let flow = JobPayload::RawFlow { value: flow, path: None, restarted_from: None };
    let result = run_job_in_new_worker_until_complete(&db, false, flow, port)
        .await
        .json_result()
        .unwrap();

    assert_eq!(
        serde_json::from_value::<ErrorResult>(result.get(0).unwrap().clone())
            .unwrap()
            .error
            .name,
        "Error"
    );

    let flow: FlowValue = serde_json::from_value(json!({
        "modules": [
            {
                "id": "a",
                "value": {
                    "type": "rawscript",
                    "language": "bun",
                    "content": "export function main(){ return [1] }",
                }
            },
            {
                "value": {
                    "branches": [
                        {"modules": [module_failure()], "skip_failure": true},
                        {"modules": [module_add_item_to_list(2, "a")]}
                ],
                    "type": "branchall",
                }
            },
        ],
    }))
    .unwrap();

    let flow = JobPayload::RawFlow { value: flow, path: None, restarted_from: None };
    let result = run_job_in_new_worker_until_complete(&db, false, flow, port)
        .await
        .json_result()
        .unwrap();

    assert_eq!(
        serde_json::from_value::<ErrorResult>(result.get(0).unwrap().clone())
            .unwrap()
            .error
            .name,
        "Error"
    );
    Ok(())
}

#[cfg(feature = "deno_core")]
#[sqlx::test(fixtures("base"))]
async fn test_branchone_nested(db: Pool<Postgres>) -> anyhow::Result<()> {
    initialize_tracing().await;
    let server = ApiServer::start(db.clone()).await?;
    let port = server.addr.port();

    let flow: FlowValue = serde_json::from_value(json!({
        "modules": [
            {
                "id": "a",
                "value": {
                    "type": "rawscript",
                    "language": "bun",
                    "content": "export function main(){ return [] }",
                }
            },
            module_add_item_to_list(1, "a"),
            {
                "id": "b",
                "value": {
                    "branches": [
                        {
                            "expr": "false",
                            "modules": []
                        },
                        {
                            "expr": "true",
                            "modules": [                {
                                "value": {
                                    "branches": [
                                        {
                                            "expr": "false",
                                            "modules": []
                                        }],
                                    "default": [module_add_item_to_list(2, "id_1")],
                                    "type": "branchone",
                                }
                            }]
                        },
                    ],
                    "default": [module_add_item_to_list(-4, "id_1")],
                    "type": "branchone",
                }
            },
            module_add_item_to_list(3, "b"),
        ],
    }))
    .unwrap();

    let flow = JobPayload::RawFlow { value: flow, path: None, restarted_from: None };
    let result = run_job_in_new_worker_until_complete(&db, false, flow, port)
        .await
        .json_result()
        .unwrap();

    assert_eq!(result, serde_json::json!([1, 2, 3]));
    Ok(())
}

#[sqlx::test(fixtures("base"))]
async fn test_branchall_nested(db: Pool<Postgres>) -> anyhow::Result<()> {
    initialize_tracing().await;
    let server = ApiServer::start(db.clone()).await?;
    let port = server.addr.port();

    let flow: FlowValue = serde_json::from_value(json!({
        "modules": [
            {
                "id": "a",
                "value": {
                    "type": "rawscript",
                    "language": "bun",
                    "content": "export function main(){ return [1] }",
                }
            },
            {
                "value": {
                    "branches": [
                        {
                            "modules": [
                                    {
                                "id": "b",
                                "value": {
                                    "branches": [
                                        {"modules": [module_add_item_to_list(2, "a")]},
                                        {"modules": [module_add_item_to_list(3, "a")]}],
                                    "type": "branchall",
                                }
                            }, {
                                "value": {
                                    "branches": [
                                        {"modules": [module_add_item_to_list(4, "b")]},
                                        {"modules": [module_add_item_to_list(5, "b")]}],
                                    "type": "branchall",
                                }
                            }
                                    ]
                        },
                        {"modules": [module_add_item_to_list(6, "a")]}],
                        // "parallel": false,
                    "type": "branchall",
                }
            },
        ],
    }))
    .unwrap();

    let flow = JobPayload::RawFlow { value: flow, path: None, restarted_from: None };
    let result = run_job_in_new_worker_until_complete(&db, false, flow, port)
        .await
        .json_result()
        .unwrap();

    println!("{:#?}", result);
    assert_eq!(
        result,
        serde_json::json!([[[[1, 2], [1, 3], 4], [[1, 2], [1, 3], 5]], [1, 6]])
    );
    Ok(())
}

#[cfg(feature = "deno_core")]
#[sqlx::test(fixtures("base"))]
async fn test_failure_module(db: Pool<Postgres>) -> anyhow::Result<()> {
    initialize_tracing().await;
    let server = ApiServer::start(db.clone()).await?;
    let port = server.addr.port();

    let flow: FlowValue = serde_json::from_value(serde_json::json!({
            "modules": [{
                "id": "a",
                "value": {
                    "input_transforms": {
                        "l": { "type": "javascript", "expr": "[]", },
                        "n": { "type": "javascript", "expr": "flow_input.n", },
                    },
                    "type": "rawscript",
                    "language": "bun",
                    "content": "export function main(n, l) { if (n == 0) throw Error(JSON.stringify(l)); return { l: [...l, 0] } }",
                },
            }, {
                "id": "b",
                "value": {
                    "input_transforms": {
                        "l": { "type": "javascript", "expr": "results.a.l", },
                        "n": { "type": "javascript", "expr": "flow_input.n", },
                    },
                    "type": "rawscript",
                    "language": "bun",
                    "content": "export function main(n, l) { if (n == 1) throw Error(JSON.stringify(l)); return { l: [...l, 1] } }",
                },
            }, {
                "value": {
                    "input_transforms": {
                        "l": { "type": "javascript", "expr": "results.b.l", },
                        "n": { "type": "javascript", "expr": "flow_input.n", },
                    },
                    "type": "rawscript",
                    "language": "bun",
                    "content": "export function main(n, l) { if (n == 2) throw Error(JSON.stringify(l)); return { l: [...l, 2] } }",
                },
            }],
            "failure_module": {
                "value": {
                    "input_transforms": { "error": { "type": "javascript", "expr": "previous_result", } },
                    "type": "rawscript",
                    "language": "bun",
                    "content": "export function main(error) { return { 'from failure module': error } }",
                }
            },
        }))
        .unwrap();

    let result =
        RunJob::from(JobPayload::RawFlow { value: flow.clone(), path: None, restarted_from: None })
            .arg("n", json!(0))
            .run_until_complete(&db, false, port)
            .await
            .json_result()
            .unwrap();

    assert!(result["from failure module"]["error"]
        .as_object()
        .unwrap()
        .get("message")
        .unwrap()
        .as_str()
        .unwrap()
        .contains("[]"));

    let result =
        RunJob::from(JobPayload::RawFlow { value: flow.clone(), path: None, restarted_from: None })
            .arg("n", json!(1))
            .run_until_complete(&db, false, port)
            .await
            .json_result()
            .unwrap();

    assert!(result["from failure module"]["error"]
        .as_object()
        .unwrap()
        .get("message")
        .unwrap()
        .as_str()
        .unwrap()
        .contains("[0]"));

    let result =
        RunJob::from(JobPayload::RawFlow { value: flow.clone(), path: None, restarted_from: None })
            .arg("n", json!(2))
            .run_until_complete(&db, false, port)
            .await
            .json_result()
            .unwrap();

    assert!(result["from failure module"]["error"]
        .as_object()
        .unwrap()
        .get("message")
        .unwrap()
        .as_str()
        .unwrap()
        .contains("[0,1]"));

    let result =
        RunJob::from(JobPayload::RawFlow { value: flow.clone(), path: None, restarted_from: None })
            .arg("n", json!(3))
            .run_until_complete(&db, false, port)
            .await
            .json_result()
            .unwrap();
    assert_eq!(json!({ "l": [0, 1, 2] }), result);
    Ok(())
}

/// Push `flow`, run it on a real worker until its first step is running, then simulate
/// `monitor::handle_zombie_jobs` reaping that step unrecoverably (its worker crashed/OOM'd)
/// by calling `handle_job_error(..., StepFailureKind::Unrecoverable, ...)` exactly as the monitor does.
/// Returns the flow's completed result.
#[cfg(feature = "deno_core")]
async fn run_flow_until_step_running_then_fail_unrecoverably(
    db: &Pool<Postgres>,
    port: u16,
    flow: FlowValue,
) -> serde_json::Value {
    use std::sync::atomic::AtomicU16;
    use std::sync::Arc;
    use tokio::sync::mpsc;
    use windmill_common::auth::create_token_for_owner;
    use windmill_common::client::AuthedClient;
    use windmill_common::KillpillSender;
    use windmill_queue::{get_queued_job_v2, MiniCompletedJob, SameWorkerPayload};
    use windmill_worker::{JobCompletedSender, SameWorkerSender, StepFailureKind};

    let flow_id =
        RunJob::from(JobPayload::RawFlow { value: flow, path: None, restarted_from: None })
            .push(db)
            .await;

    let db_ = db.clone();
    in_test_worker(
        db,
        async move {
            let db = db_;

            // Wait for the first step to be running on the worker.
            let step_job = loop {
                tokio::time::sleep(std::time::Duration::from_millis(200)).await;
                let running = sqlx::query_scalar!(
                    "SELECT q.id FROM v2_job_queue q JOIN v2_job j USING (id)
                     WHERE j.parent_job = $1 AND q.running = true",
                    flow_id
                )
                .fetch_optional(&db)
                .await
                .unwrap();
                if let Some(step_id) = running {
                    if let Some(job) = get_queued_job_v2(&db, &step_id).await.unwrap() {
                        break job;
                    }
                }
            };

            // The dummy `same_worker_tx` mirrors the monitor, which has no live worker channel.
            let (sw_tx, _sw_rx) = mpsc::channel::<SameWorkerPayload>(1);
            let sw_tx = SameWorkerSender(sw_tx, Arc::new(AtomicU16::new(0)));
            let (jc_tx, _jc_rx) = JobCompletedSender::new_never_used();
            let (_kp_tx, kp_rx) = KillpillSender::new(1);
            let token = create_token_for_owner(
                &db,
                "test-workspace",
                "u/test-user",
                "",
                100,
                "",
                &windmill_test_utils::queued_job_id(&db).await,
                None,
                None,
            )
            .await
            .unwrap();
            let client = AuthedClient::new(
                format!("http://localhost:{port}"),
                "test-workspace".to_string(),
                token,
                None,
            );

            windmill_worker::result_processor::handle_job_error(
                &db,
                &client,
                &MiniCompletedJob::from(step_job),
                0,
                None,
                windmill_common::error::Error::ExecutionErr(
                    "simulated worker OOM crash".to_string(),
                ),
                StepFailureKind::Unrecoverable,
                Some(&sw_tx),
                "",
                "test-monitor",
                jc_tx,
                &kp_rx,
            )
            .await;

            // The flow should now run its failure module and complete.
            loop {
                tokio::time::sleep(std::time::Duration::from_millis(200)).await;
                let done = sqlx::query_scalar!(
                    "SELECT EXISTS(SELECT 1 FROM v2_job_completed WHERE id = $1)",
                    flow_id
                )
                .fetch_one(&db)
                .await
                .unwrap()
                .unwrap_or(false);
                if done {
                    break;
                }
            }
        },
        port,
    )
    .await;

    completed_job(flow_id, db).await.json_result().unwrap()
}

/// The hanging-forever first step: only ever completed by the simulated zombie handler.
#[cfg(feature = "deno_core")]
fn hanging_step_value() -> serde_json::Value {
    serde_json::json!({
        "input_transforms": {},
        "type": "rawscript",
        "language": "bun",
        "content": "export async function main() { await new Promise((r) => setTimeout(r, 600000)); }",
    })
}

/// The error handler module that marks itself so tests can assert it ran.
#[cfg(feature = "deno_core")]
fn marker_failure_module() -> serde_json::Value {
    serde_json::json!({
        "value": {
            "input_transforms": { "error": { "type": "javascript", "expr": "previous_result", } },
            "type": "rawscript",
            "language": "bun",
            "content": "export function main(error) { return { handled_unrecoverable: true, error } }",
        }
    })
}

/// Regression test for WIN-2070: a flow step that fails *unrecoverably* — e.g. its worker was
/// OOM-killed and the failure is surfaced by the zombie job handler — must still trigger the
/// flow's error handler (failure module). Previously, `unrecoverable` failures silently
/// completed the flow with an error and skipped the failure module entirely.
#[cfg(feature = "deno_core")]
#[sqlx::test(fixtures("base"))]
async fn test_failure_module_triggered_on_unrecoverable_failure(
    db: Pool<Postgres>,
) -> anyhow::Result<()> {
    initialize_tracing().await;
    let server = ApiServer::start(db.clone()).await?;
    let port = server.addr.port();

    let flow: FlowValue = serde_json::from_value(serde_json::json!({
        "modules": [{ "id": "a", "value": hanging_step_value() }],
        "failure_module": marker_failure_module(),
    }))
    .unwrap();

    let result = run_flow_until_step_running_then_fail_unrecoverably(&db, port, flow).await;

    server.close().await.unwrap();

    assert_eq!(
        result["handled_unrecoverable"],
        json!(true),
        "failure module (flow error handler) should run for an unrecoverable step failure, got: {result}"
    );
    Ok(())
}

/// WIN-2070: an unrecoverable failure must NOT be retried even when the step has a retry
/// policy — the original worker is gone, so retrying is pointless. It should fall straight
/// through to the error handler (failure module) instead.
#[cfg(feature = "deno_core")]
#[sqlx::test(fixtures("base"))]
async fn test_unrecoverable_failure_skips_retry_runs_failure_module(
    db: Pool<Postgres>,
) -> anyhow::Result<()> {
    initialize_tracing().await;
    let server = ApiServer::start(db.clone()).await?;
    let port = server.addr.port();

    let flow: FlowValue = serde_json::from_value(serde_json::json!({
        "modules": [{
            "id": "a",
            "value": hanging_step_value(),
            "retry": { "constant": { "attempts": 5, "seconds": 0 } },
        }],
        "failure_module": marker_failure_module(),
    }))
    .unwrap();

    let result = run_flow_until_step_running_then_fail_unrecoverably(&db, port, flow).await;

    server.close().await.unwrap();

    assert_eq!(
        result["handled_unrecoverable"],
        json!(true),
        "unrecoverable failure should skip retry and run the failure module, got: {result}"
    );
    Ok(())
}

/// WIN-2070: an unrecoverable failure on a `continue_on_error` step must still route to the
/// error handler rather than silently advancing to the next step (which would hide the worker
/// death). A normal failure on a `continue_on_error` step is tolerated and the flow continues;
/// a worker crash/OOM is not.
#[cfg(feature = "deno_core")]
#[sqlx::test(fixtures("base"))]
async fn test_unrecoverable_failure_on_continue_on_error_runs_failure_module(
    db: Pool<Postgres>,
) -> anyhow::Result<()> {
    initialize_tracing().await;
    let server = ApiServer::start(db.clone()).await?;
    let port = server.addr.port();

    // Step 'a' hangs (and tolerates failures via continue_on_error); step 'b' would run next
    // if the unrecoverable failure were (wrongly) tolerated.
    let flow: FlowValue = serde_json::from_value(serde_json::json!({
        "modules": [
            {
                "id": "a",
                "value": hanging_step_value(),
                "continue_on_error": true,
            },
            {
                "id": "b",
                "value": {
                    "input_transforms": {},
                    "type": "rawscript",
                    "language": "bun",
                    "content": "export function main() { return { ran_b: true }; }",
                },
            },
        ],
        "failure_module": marker_failure_module(),
    }))
    .unwrap();

    let result = run_flow_until_step_running_then_fail_unrecoverably(&db, port, flow).await;

    server.close().await.unwrap();

    assert_eq!(
        result["handled_unrecoverable"],
        json!(true),
        "unrecoverable failure on a continue_on_error step should run the failure module, got: {result}"
    );
    assert!(
        result.get("ran_b").is_none(),
        "the step after a continue_on_error step must NOT run on an unrecoverable failure, got: {result}"
    );
    Ok(())
}

/// A failure the flow goes past because of `continue_on_error` is recorded on the root flow's
/// status, including one inside a loop iteration's subflow.
#[cfg(feature = "deno_core")]
#[sqlx::test(fixtures("base"))]
async fn test_continue_on_error_recorded_on_root(db: Pool<Postgres>) -> anyhow::Result<()> {
    initialize_tracing().await;
    let server = ApiServer::start(db.clone()).await?;
    let port = server.addr.port();

    let failing = |id: &str| {
        json!({"id": id, "continue_on_error": true, "value": {
            "type": "rawscript", "language": "bun", "input_transforms": {},
            "content": "export function main() { throw new Error('boom'); }",
        }})
    };
    let flow: FlowValue = serde_json::from_value(json!({
        "modules": [
            failing("a"),
            {"id": "loop", "value": {
                "type": "forloopflow", "parallel": true, "skip_failures": false,
                "iterator": {"type": "static", "value": [1, 2]},
                "modules": [failing("b"), {"id": "c", "value": {"type": "identity"}}],
            }},
        ],
    }))
    .unwrap();

    let job = RunJob::from(JobPayload::RawFlow { value: flow, path: None, restarted_from: None })
        .run_until_complete(&db, false, port)
        .await;
    server.close().await.unwrap();

    assert!(job.success, "{:?}", job.json_result());
    let mut recorded: Vec<(String, Uuid, Option<Uuid>)> = sqlx::query_as(
        "SELECT e->>'id', (e->>'job')::uuid, j.parent_job
         FROM v2_job_completed c, JSONB_ARRAY_ELEMENTS(c.flow_status->'continued_on_error') e
         JOIN v2_job j ON j.id = (e->>'job')::uuid
         WHERE c.id = $1",
    )
    .bind(job.id)
    .fetch_all(&db)
    .await?;
    recorded.sort();
    let ids: Vec<&str> = recorded.iter().map(|(id, ..)| id.as_str()).collect();
    assert_eq!(ids, vec!["a", "b", "b"]);
    assert_eq!(recorded[0].2, Some(job.id));
    assert_ne!(recorded[1].1, recorded[2].1);
    assert_ne!(
        recorded[1].2,
        Some(job.id),
        "b runs in an iteration's subflow"
    );
    Ok(())
}

#[cfg(feature = "deno_core")]
#[sqlx::test(fixtures("base"))]
async fn test_run_wait_result_early_return_with_failure_module(
    db: Pool<Postgres>,
) -> anyhow::Result<()> {
    initialize_tracing().await;
    let server = ApiServer::start(db.clone()).await?;
    let port = server.addr.port();

    let flow: FlowValue = serde_json::from_value(serde_json::json!({
        "modules": [{
            "id": "a",
            "value": {
                "type": "rawscript",
                "language": "bun",
                "input_transforms": {},
                "content": "export function main() { throw new Error('boom'); }",
            },
        }],
        "failure_module": {
            "value": {
                "type": "rawscript",
                "language": "bun",
                "input_transforms": {},
                "content": "export function main() { return { recovered: true } }",
            },
        },
    }))
    .unwrap();

    let completed =
        RunJob::from(JobPayload::RawFlow { value: flow, path: None, restarted_from: None })
            .run_until_complete(&db, false, port)
            .await;

    // Sanity: flow result is the failure_module's output.
    assert_eq!(
        json!({ "recovered": true }),
        completed.json_result().unwrap()
    );

    let read_body = |response: axum::response::Response| async move {
        let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap();
        serde_json::from_slice::<serde_json::Value>(&bytes).unwrap()
    };

    // has_failure_module=false: legacy behavior — return the early_return node's failure.
    let resp_a_only = windmill_api::jobs::run_wait_result(
        &db,
        completed.id,
        "test-workspace",
        Some("a".to_string()),
        false,
        "test-user",
    )
    .await
    .unwrap();
    let body_a_only = read_body(resp_a_only).await;
    let body_a_only_str = body_a_only.to_string();
    assert!(
        body_a_only_str.contains("boom"),
        "expected node 'a' failure, got {body_a_only_str}",
    );
    assert!(
        !body_a_only_str.contains("recovered"),
        "expected node 'a' failure, not failure_module output; got {body_a_only_str}",
    );

    // has_failure_module=true: skip the early_return node's failure and return the
    // failure_module's recovered result instead.
    let resp_with_fm = windmill_api::jobs::run_wait_result(
        &db,
        completed.id,
        "test-workspace",
        Some("a".to_string()),
        true,
        "test-user",
    )
    .await
    .unwrap();
    let body_with_fm = read_body(resp_with_fm).await;
    assert_eq!(json!({ "recovered": true }), body_with_fm);

    Ok(())
}

/// An early-return node inside a branch to one resolves while the flow is still running when its
/// branch is taken, and falls back to the flow's final result when it is not. A nested branch to
/// all resolves to its list, though its status is not in the root flow's modules.
#[cfg(all(feature = "deno_core", feature = "quickjs"))]
#[sqlx::test(fixtures("base"))]
async fn test_run_wait_result_early_return_inside_branch_one(
    db: Pool<Postgres>,
) -> anyhow::Result<()> {
    initialize_tracing().await;
    let server = ApiServer::start(db.clone()).await?;
    let port = server.addr.port();

    let returns = |v: &str, sleep_ms: u64| {
        json!({
            "type": "rawscript",
            "language": "deno",
            "input_transforms": {},
            "content": format!(
                "export async function main() {{ await new Promise((r) => setTimeout(r, {sleep_ms})); return '{v}' }}"
            ),
        })
    };
    let flow: FlowValue = serde_json::from_value(json!({
        "modules": [
            {
                "id": "a",
                "value": {
                    "type": "branchone",
                    "branches": [{ "expr": "flow_input.take", "modules": [
                        {
                            "id": "b",
                            "value": {
                                "type": "branchone",
                                "branches": [],
                                "default": [{ "id": "c", "value": returns("c", 0) }],
                            },
                        },
                        {
                            "id": "e",
                            "value": {
                                "type": "branchall",
                                "branches": [{ "modules": [{ "id": "f", "value": returns("f", 0) }] }],
                            },
                        },
                    ] }],
                    "default": [],
                },
            },
            { "id": "d", "value": returns("d", 3000) },
        ],
    }))
    .unwrap();

    for (early_return, take, expected) in [
        ("c", true, json!("c")),
        ("c", false, json!("d")),
        ("e", true, json!(["f"])),
    ] {
        let mut flow = flow.clone();
        flow.early_return = Some(early_return.to_string());
        let id =
            RunJob::from(JobPayload::RawFlow { value: flow, path: None, restarted_from: None })
                .arg("take", json!(take))
                .push(&db)
                .await;

        // The completion check runs inside the worker's lifetime: the worker finishes `d` before
        // quitting, so checking afterwards would always see the flow completed.
        let (resp, flow_completed) = in_test_worker(
            windmill_common::worker::Connection::Sql(db.clone()),
            async {
                let resp = windmill_api::jobs::run_wait_result(
                    &db,
                    id,
                    "test-workspace",
                    Some(early_return.to_string()),
                    false,
                    "test-user",
                )
                .await
                .unwrap();
                let completed: bool = sqlx::query_scalar(
                    "SELECT EXISTS(SELECT 1 FROM v2_job_completed WHERE id = $1)",
                )
                .bind(id)
                .fetch_one(&db)
                .await
                .unwrap();
                (resp, completed)
            },
            port,
        )
        .await;
        // Only the taken branch returns before `d` finishes sleeping.
        assert_eq!(flow_completed, !take, "{early_return}, take = {take}");

        let bytes = axum::body::to_bytes(resp.into_body(), usize::MAX).await?;
        let body: serde_json::Value = serde_json::from_slice(&bytes)?;
        assert_eq!(expected, body, "{early_return}, take = {take}");
    }

    Ok(())
}

/// The step whose stream `run_and_stream` follows: the early-return step inside branches to one
/// and to all, the last step when the early-return step's branch is not taken, and neither when
/// the early-return step ran inside a loop. Only a deployed flow reads `early_return` here.
#[cfg(all(feature = "deno_core", feature = "quickjs"))]
#[sqlx::test(fixtures("base"))]
async fn test_early_return_stream_job_inside_branches(db: Pool<Postgres>) -> anyhow::Result<()> {
    initialize_tracing().await;
    let server = ApiServer::start(db.clone()).await?;
    let port = server.addr.port();

    let streams = |v: &str| {
        json!({
            "type": "rawscript",
            "language": "deno",
            "input_transforms": {},
            "content": format!(
                "export async function main() {{ console.log('WM_STREAM: {v}'); await new Promise((r) => setTimeout(r, 1000)); return '{v}' }}"
            ),
        })
    };
    let modules = json!([
        {
            "id": "a",
            "value": {
                "type": "branchone",
                "branches": [{ "expr": "flow_input.take", "modules": [
                    {
                        "id": "b",
                        "value": {
                            "type": "branchall",
                            "branches": [{ "modules": [{ "id": "c", "value": streams("c") }] }],
                        },
                    },
                    {
                        "id": "l",
                        "value": {
                            "type": "forloopflow",
                            "iterator": { "type": "javascript", "expr": "[1]" },
                            "skip_failures": false,
                            // Two steps, so the loop body is not inlined into the iteration job.
                            "modules": [
                                { "id": "j", "value": streams("j") },
                                { "id": "m", "value": { "type": "identity" } },
                            ],
                        },
                    },
                ] }],
                "default": [],
            },
        },
        { "id": "d", "value": streams("d") },
    ]);

    for (version, early_return, take, expected) in [
        (1, "c", true, Some("c")),
        (2, "c", false, Some("d")),
        (3, "j", true, None),
    ] {
        let path = format!("f/system/early_return_stream_{version}");
        let value = json!({ "modules": modules, "early_return": early_return });
        sqlx::query(
            "INSERT INTO flow(workspace_id, summary, description, path, versions, schema, value, edited_by) VALUES ('test-workspace', '', '', $1, ARRAY[$2]::bigint[], '{}'::jsonb, $3, 'system')",
        )
        .bind(&path)
        .bind(version)
        .bind(&value)
        .execute(&db)
        .await?;
        sqlx::query(
            "INSERT INTO flow_version(id, workspace_id, path, schema, value, created_by) VALUES ($1, 'test-workspace', $2, '{}'::jsonb, $3, 'system')",
        )
        .bind(version)
        .bind(&path)
        .bind(&value)
        .execute(&db)
        .await?;
        RunJob::from(JobPayload::FlowDependencies {
            path: path.clone(),
            dedicated_worker: None,
            version,
            debouncing_settings: Default::default(),
        })
        .run_until_complete(&db, false, port)
        .await;

        let completed = RunJob::from(JobPayload::Flow {
            path,
            dedicated_worker: None,
            apply_preprocessor: false,
            labels: None,
            version,
            job_token_scopes: None,
        })
        .arg("take", json!(take))
        .run_until_complete(&db, false, port)
        .await;

        let stream_step: Option<String> = sqlx::query_scalar(
            "SELECT flow_step_id FROM v2_job
            WHERE id = (SELECT (flow_status->>'stream_job')::uuid FROM v2_job_completed WHERE id = $1)",
        )
        .bind(completed.id)
        .fetch_optional(&db)
        .await?;
        assert_eq!(
            expected.map(String::from),
            stream_step,
            "{early_return}, take = {take}"
        );
    }

    Ok(())
}

/// `recover: true` from the error handler of a step that fails inside a loop turns the flow
/// green, as it does for a top-level step, without changing which steps run: a loop that
/// stops at a failed iteration still stops there, one that skips failures still carries on.
#[cfg(feature = "deno_core")]
#[sqlx::test(fixtures("base"))]
async fn test_failure_module_recover_inside_loop(db: Pool<Postgres>) -> anyhow::Result<()> {
    initialize_tracing().await;
    let server = ApiServer::start(db.clone()).await?;
    let port = server.addr.port();

    let failing_loop = |skip_failures: bool| {
        json!({
            "id": "loop",
            "value": {
                "type": "forloopflow",
                "iterator": { "type": "static", "value": [1, 2, 3] },
                "skip_failures": skip_failures,
                "modules": [{
                    "id": "a",
                    "value": {
                        "input_transforms": {},
                        "type": "rawscript",
                        "language": "bun",
                        "content": "export function main() { throw new Error('boom'); }",
                    },
                }],
            },
        })
    };
    let run = |loop_step: serde_json::Value| {
        let flow: FlowValue = serde_json::from_value(json!({
            "modules": [loop_step, {
                "id": "b",
                "value": {
                    "input_transforms": {},
                    "type": "rawscript",
                    "language": "bun",
                    "content": "export function main() { return { ran_b: true } }",
                },
            }],
            "failure_module": {
                "value": {
                    "input_transforms": {},
                    "type": "rawscript",
                    "language": "bun",
                    "content": "export function main() { return { handled: true, recover: true } }",
                },
            },
        }))
        .unwrap();
        RunJob::from(JobPayload::RawFlow { value: flow, path: None, restarted_from: None })
            .run_until_complete(&db, false, port)
    };
    let handler_runs = || {
        sqlx::query_scalar::<_, i64>(
            "SELECT count(*) FROM v2_job_completed c JOIN v2_job j USING (id)
             WHERE j.kind = 'preview' AND c.result @> '{\"handled\": true}'::jsonb",
        )
        .fetch_one(&db)
    };

    let stopped = run(failing_loop(false)).await;
    let stopped_handler_runs = handler_runs().await?;
    let skipping = run(failing_loop(true)).await;
    let skipping_handler_runs = handler_runs().await? - stopped_handler_runs;
    // A parallel node counts its iterations' stored status: an iteration that ended on a
    // recovered failure must still be stored as failed there.
    let parallel = run(json!({
        "id": "par",
        "value": {
            "type": "forloopflow",
            "iterator": { "type": "static", "value": [1, 2] },
            "parallel": true,
            "skip_failures": false,
            "modules": [failing_loop(false)],
        },
    }))
    .await;
    // A recovery the inner loop absorbs, then an error raised starting the next step: that
    // error is a new failure and must leave the flow failed.
    #[cfg(feature = "quickjs")]
    let chaining_error = run(json!({
        "id": "outer",
        "value": {
            "type": "forloopflow",
            "iterator": { "type": "static", "value": [1] },
            "skip_failures": false,
            "modules": [failing_loop(true), {
                "id": "guarded",
                "skip_if": { "expr": "missingFunction()" },
                "value": { "input_transforms": {}, "type": "identity" },
            }],
        },
    }))
    .await;

    server.close().await.unwrap();

    #[cfg(feature = "quickjs")]
    assert!(
        !chaining_error.success,
        "an error no handler recovered must keep the flow failed"
    );

    assert!(
        stopped.success,
        "a recovered failure inside a loop should end the flow as a success"
    );
    assert!(
        stopped.json_result().unwrap().get("ran_b").is_none(),
        "the step after the loop must not run, as without recovery"
    );
    assert_eq!(
        stopped_handler_runs, 1,
        "the loop must stop at the first failed iteration"
    );

    assert!(skipping.success);
    assert_eq!(
        skipping.json_result().unwrap(),
        json!({ "ran_b": true }),
        "a loop that skips failures runs every iteration and the following step"
    );
    assert_eq!(skipping_handler_runs, 3);

    assert!(
        !parallel
            .json_result()
            .unwrap()
            .to_string()
            .contains("ran_b"),
        "the parallel loop fails as without recovery, so the step after it must not run"
    );
    Ok(())
}

/// A loop skipping failures fails once `failure_threshold` iterations have failed: a sequential
/// loop runs no further iteration, a parallel one cancels the iterations not started yet. An error
/// handler recovering the failed iterations does not lift the threshold.
#[cfg(feature = "deno_core")]
#[sqlx::test(fixtures("base"))]
async fn test_loop_failure_threshold(db: Pool<Postgres>) -> anyhow::Result<()> {
    initialize_tracing().await;
    let server = ApiServer::start(db.clone()).await?;
    let port = server.addr.port();

    let run = |parallel: bool, recovering_handler: bool| {
        // Recovered, every iteration ends as a success job, so the loop fails on the threshold
        // alone only if it is reached on the last iteration.
        let items = if recovering_handler {
            json!([1, 2])
        } else {
            json!([1, 2, 3, 4, 5])
        };
        let mut flow = json!({
            "modules": [{
                "id": "loop",
                "value": {
                    "type": "forloopflow",
                    "iterator": { "type": "static", "value": items },
                    "skip_failures": true,
                    "failure_threshold": 2,
                    "parallel": parallel,
                    "parallelism": { "type": "static", "value": 1 },
                    "modules": [{
                        "id": "a",
                        "value": {
                            "input_transforms": {},
                            "type": "rawscript",
                            "language": "bun",
                            "content": "export function main() { throw new Error('boom'); }",
                        },
                    }],
                },
            }, {
                "id": "b",
                "value": {
                    "input_transforms": {},
                    "type": "rawscript",
                    "language": "bun",
                    "content": "export function main() { return { ran_b: true } }",
                },
            }],
        });
        if recovering_handler {
            flow["failure_module"] = json!({
                "value": {
                    "input_transforms": { "error": { "type": "javascript", "expr": "error" } },
                    "type": "rawscript",
                    "language": "bun",
                    "content": "export function main(error: any) { \
                        return { handled: error.name, recover: error.name !== 'FailureThresholdReached' } }",
                },
            });
        }
        let flow: FlowValue = serde_json::from_value(flow).unwrap();
        RunJob::from(JobPayload::RawFlow { value: flow, path: None, restarted_from: None })
            .run_until_complete(&db, false, port)
    };
    let iteration_statuses = |flow: Uuid| {
        sqlx::query_scalar::<_, String>(
            "SELECT c.status::text FROM v2_job_completed c JOIN v2_job j USING (id)
             WHERE j.parent_job = $1 ORDER BY c.status::text",
        )
        .bind(flow)
        .fetch_all(&db)
    };

    let sequential = run(false, false).await;
    let sequential_iterations = iteration_statuses(sequential.id).await?;
    let parallel = run(true, false).await;
    let parallel_iterations = iteration_statuses(parallel.id).await?;
    let recovered = run(true, true).await;
    let recovered_iterations = iteration_statuses(recovered.id).await?;
    // A while loop with no stop condition ends only on its threshold, here an expression.
    let while_flow: FlowValue = serde_json::from_value(json!({
        "modules": [{
            "id": "loop",
            "value": {
                "type": "whileloopflow",
                "skip_failures": true,
                "failure_threshold": { "type": "javascript", "expr": "1 + 2" },
                "modules": [{
                    "id": "a",
                    "value": {
                        "input_transforms": {},
                        "type": "rawscript",
                        "language": "bun",
                        "content": "export function main() { throw new Error('boom'); }",
                    },
                }],
            },
        }],
    }))
    .unwrap();
    let while_loop =
        RunJob::from(JobPayload::RawFlow { value: while_flow, path: None, restarted_from: None })
            .run_until_complete(&db, false, port)
            .await;
    let while_iterations = iteration_statuses(while_loop.id).await?;
    // A percentage of an empty list is 0, which an empty loop never evaluates.
    let empty_flow: FlowValue = serde_json::from_value(json!({
        "modules": [{
            "id": "loop",
            "value": {
                "type": "forloopflow",
                "iterator": { "type": "static", "value": [] },
                "skip_failures": true,
                "failure_threshold": { "type": "javascript", "expr": "Math.ceil([].length * 0.1)" },
                "modules": [],
            },
        }],
    }))
    .unwrap();
    let empty_loop =
        RunJob::from(JobPayload::RawFlow { value: empty_flow, path: None, restarted_from: None })
            .run_until_complete(&db, false, port)
            .await;
    server.close().await.unwrap();
    assert!(empty_loop.success, "{:?}", empty_loop.json_result());

    for job in [&sequential, &parallel, &while_loop] {
        assert!(!job.success, "reaching the threshold must fail the flow");
        assert_eq!(
            job.json_result().unwrap()["error"]["name"],
            "FailureThresholdReached"
        );
    }
    assert_eq!(sequential_iterations, ["failure", "failure"]);
    assert_eq!(while_iterations, ["failure", "failure", "failure"]);
    assert_eq!(
        parallel_iterations,
        ["canceled", "canceled", "canceled", "failure", "failure"]
    );
    // Both iterations and the handler of the threshold error.
    assert_eq!(recovered_iterations, ["success", "success", "success"]);
    assert!(!recovered.success, "recovered iterations still count");
    assert_eq!(
        recovered.json_result().unwrap()["handled"],
        "FailureThresholdReached",
        "the handler must see the threshold error and the step after the loop must not run"
    );
    Ok(())
}

#[cfg(feature = "python")]
#[sqlx::test(fixtures("base"))]
async fn test_flow_lock_all(db: Pool<Postgres>) -> anyhow::Result<()> {
    use futures::StreamExt;
    initialize_tracing().await;
    let server = ApiServer::start(db.clone()).await?;
    let port = server.addr.port();

    let flow: windmill_api_client::types::OpenFlow = serde_json::from_value(serde_json::json!({
        "summary": "",
        "description": "",
        "value": {
            "modules": [
                {
                    "id": "a",
                    "value": {
                        "lock": null,
                        "path": null,
                        "type": "rawscript",
                        "content": "import wmill\n\ndef main():\n  return \"Test\"\n",
                        "language": "python3",
                        "input_transforms": {}
                    },
                    "summary": null,
                    "stop_after_if": null,
                    "input_transforms": {}
                },
                {
                    "id": "b",
                    "value": {
                        "lock": null,
                        "path": null,
                        "type": "rawscript",
                        // Any remote specifier exercises deno lock generation; jsr is the
                        // registry Deno maintains, so prefer it over `deno.land/x`.
                        "content": "import { encodeBase64 } from \"jsr:@std/encoding@1/base64\"\n\nexport async function main() {\n  return encodeBase64(\"test\")\n}\n",
                        "language": "deno",
                        "input_transforms": {}
                    },
                    "summary": null,
                    "stop_after_if": null,
                    "input_transforms": {}
                },
                {
                    "id": "c",
                    "value": {
                        "lock": null,
                        "path": null,
                        "type": "rawscript",
                        "content": "package inner\n\nimport (\n\t\"fmt\"\n\t\"rsc.io/quote\"\n  wmill \"github.com/windmill-labs/windmill-go-client\"\n)\n\n// the main must return (interface{}, error)\n\nfunc main() (interface{}, error) {\n\tfmt.Println(\"Hello, World\")\n  // v, _ := wmill.GetVariable(\"g/all/pretty_secret\")\n  return \"Test\"\n}\n",
                        "language": "go",
                        "input_transforms": {}
                    },
                    "summary": null,
                    "stop_after_if": null,
                    "input_transforms": {}
                },
                {
                    "id": "d",
                    "value": {
                        "lock": null,
                        "path": null,
                        "type": "rawscript",
                        "content": "\n# the last line of the stdout is the return value\necho \"Hello $msg\"\n",
                        "language": "bash",
                        "input_transforms": {}
                    },
                    "summary": null,
                    "stop_after_if": null,
                    "input_transforms": {}
                }
            ],
            "failure_module": null
        },
        "schema": {
            "type": "object",
            "$schema": "https://json-schema.org/draft/2020-12/schema",
            "required": [],
            "properties": {}
        }
    }))
    .unwrap();

    let client = windmill_api_client::create_client(
        &format!("http://localhost:{port}"),
        "SECRET_TOKEN".to_owned(),
    );
    // Every module resolves a dependency from an external registry, and a registry failure
    // writes `lock: null` for that module and fails the job — which the assertion below can
    // only report as a module dump. So retry once, and keep the job's own error: without it
    // a registry outage is indistinguishable from a broken locker.
    let mut locked_path = None;
    let mut last_error = None;
    for attempt in 0..2 {
        let path = format!(
            "g/all/flow_lock_all{}",
            if attempt == 0 { "" } else { "_retry" }
        );
        client
            .create_flow(
                "test-workspace",
                &CreateFlowBody {
                    open_flow_w_path: windmill_api_client::types::OpenFlowWPath {
                        open_flow: flow.clone(),
                        path: path.clone(),
                        tag: None,
                        ws_error_handler_muted: None,
                        priority: None,
                        dedicated_worker: None,
                        timeout: None,
                        visible_to_runner_only: None,
                        on_behalf_of_email: None,
                    },
                    deployment_message: None,
                    draft_only: None,
                },
            )
            .await
            .unwrap();
        let mut str = listen_for_completed_jobs(&db).await;
        let listen_first_job = str.next();
        let uuid = in_test_worker(&db, listen_first_job, port)
            .await
            .expect("the flow dependency job should complete");
        let job = completed_job(uuid, &db).await;
        if job.success {
            locked_path = Some(path);
            break;
        }
        last_error = Some(job.result);
    }
    let Some(locked_path) = locked_path else {
        panic!(
            "flow dependency job failed to lock every module, twice. Last error: {last_error:?}"
        );
    };

    let modules = client
        .get_flow_by_path("test-workspace", &locked_path, None)
        .await
        .unwrap()
        .open_flow
        .value
        .modules;
    modules.into_iter()
        .for_each(|m| {
            assert!(matches!(
                m.value,
                windmill_api_client::types::FlowModuleValue::RawScript(RawScript {
                    language: windmill_api_client::types::RawScriptLanguage::Bash,
                    lock: Some(ref lock),
                    ..
                }) if lock.is_empty())
                || matches!(
                m.value,
                windmill_api_client::types::FlowModuleValue::RawScript(RawScript{
                    language: windmill_api_client::types::RawScriptLanguage::Go | windmill_api_client::types::RawScriptLanguage::Python3 | windmill_api_client::types::RawScriptLanguage::Deno,
                    lock: Some(ref lock),
                    ..
                }) if !lock.is_empty()),
            "{:?}", m.value
            );
        });
    Ok(())
}

/// Lets flow steps use `tags` while it lives: a step follows the workspace's custom tags, even in
/// a superadmin's flow. Its tests are `#[serial]` with the others that set custom tags.
struct AllowedStepTags;

impl AllowedStepTags {
    fn new(tags: &[&str]) -> Self {
        windmill_common::worker::CUSTOM_TAGS_PER_WORKSPACE.store(std::sync::Arc::new(
            windmill_common::worker::CustomTags::from(tags.iter().map(|t| t.to_string()).collect()),
        ));
        Self
    }
}

impl Drop for AllowedStepTags {
    fn drop(&mut self) {
        windmill_common::worker::CUSTOM_TAGS_PER_WORKSPACE.store(std::sync::Arc::new(
            windmill_common::worker::CustomTags::default(),
        ));
    }
}

/// A deployed flow runs a multi-step loop body as the flow node its deploy stored, which
/// carries its own copy of the flow's `preserve_step_tags`. A preview never loads that node.
#[sqlx::test(fixtures("base"))]
#[serial]
async fn test_saved_flow_preserves_nested_step_tags(db: Pool<Postgres>) -> anyhow::Result<()> {
    use futures::StreamExt;
    let _tags = AllowedStepTags::new(&["bun", "python3"]);

    initialize_tracing().await;
    let server = ApiServer::start(db.clone()).await?;
    let port = server.addr.port();
    let client = reqwest::Client::new();
    let flow = json!({
        "path": "g/all/saved_step_tags", "summary": "", "description": "", "tag": "python3",
        "schema": { "type": "object", "properties": {}, "required": [] },
        "value": {
            "preserve_step_tags": true,
            "modules": [{
                "id": "loop",
                "value": {
                    "type": "forloopflow", "skip_failures": false,
                    "iterator": { "type": "static", "value": [2, 3] },
                    "modules": [{
                        "id": "own_tag",
                        "value": {
                            "type": "rawscript", "language": "bun", "lock": "", "tag": "bun",
                            "content": "export function main(n: number) { return n * n; }",
                            "input_transforms": {
                                "n": { "type": "javascript", "expr": "flow_input.iter.value" }
                            }
                        }
                    }, {
                        "id": "untagged",
                        "value": {
                            "type": "rawscript", "language": "bun", "lock": "",
                            "content": "export function main(n: number) { return n + 1; }",
                            "input_transforms": {
                                "n": { "type": "javascript", "expr": "results.own_tag" }
                            }
                        }
                    }]
                }
            }]
        }
    });
    let mut completed = listen_for_completed_jobs(&db).await;
    client
        .post(format!(
            "http://localhost:{port}/api/w/test-workspace/flows/create"
        ))
        .bearer_auth("SECRET_TOKEN")
        .json(&flow)
        .send()
        .await?
        .error_for_status()?;
    let deployment = in_test_worker(&db, completed.next(), port).await.unwrap();
    let deployed = completed_job(deployment, &db).await;
    assert!(deployed.success, "{:?}", deployed.result);

    let job_id = client
        .post(format!(
            "http://localhost:{port}/api/w/test-workspace/jobs/run/f/g/all/saved_step_tags"
        ))
        .bearer_auth("SECRET_TOKEN")
        .json(&json!({}))
        .send()
        .await?
        .error_for_status()?
        .text()
        .await?
        .parse::<Uuid>()?;
    in_test_worker(&db, completed.find(&job_id), port).await;
    let job = completed_job(job_id, &db).await;
    assert!(job.success, "{:?}", job.result);
    let tags = sqlx::query_as::<_, (String, String)>(
        "WITH RECURSIVE descendants AS (
            SELECT id FROM v2_job WHERE id = $1
            UNION ALL
            SELECT child.id FROM v2_job child JOIN descendants ON child.parent_job = descendants.id
        )
        SELECT DISTINCT flow_step_id, tag FROM v2_job
        WHERE id IN (SELECT id FROM descendants) AND flow_step_id IN ('own_tag', 'untagged')
        ORDER BY flow_step_id, tag",
    )
    .bind(job_id)
    .fetch_all(&db)
    .await?;
    assert_eq!(
        tags,
        vec![
            ("own_tag".to_owned(), "bun".to_owned()),
            ("untagged".to_owned(), "python3".to_owned())
        ]
    );
    Ok(())
}

/// An untagged subflow runs on its caller's tag, so its steps follow the caller's
/// `preserve_step_tags` even though the subflow's own setting is off. A subflow that declares
/// the same tag itself keeps its own setting.
#[sqlx::test(fixtures("base"))]
#[serial]
async fn test_subflow_steps_follow_caller_preserve_step_tags(
    db: Pool<Postgres>,
) -> anyhow::Result<()> {
    use futures::StreamExt;
    let _tags = AllowedStepTags::new(&["bun", "python3"]);

    initialize_tracing().await;
    let server = ApiServer::start(db.clone()).await?;
    let port = server.addr.port();
    let client = reqwest::Client::new();
    let subflow = |path: &str, tag: Option<&str>, tagged_step: &str| {
        json!({
            "path": path, "summary": "", "description": "", "tag": tag,
            "schema": { "type": "object", "properties": {}, "required": [] },
            "value": {
                "modules": [{
                    "id": tagged_step,
                    "value": {
                        "type": "rawscript", "language": "bun", "lock": "", "tag": "bun",
                        "content": "export function main() { return 1; }",
                        "input_transforms": {}
                    }
                }, {
                    "id": format!("{tagged_step}_untagged"),
                    "value": {
                        "type": "rawscript", "language": "bun", "lock": "",
                        "content": "export function main() { return 2; }",
                        "input_transforms": {}
                    }
                }]
            }
        })
    };
    let caller = json!({
        "path": "g/all/preserving_caller", "summary": "", "description": "", "tag": "python3",
        "schema": { "type": "object", "properties": {}, "required": [] },
        "value": {
            "preserve_step_tags": true,
            "modules": [{
                "id": "sub",
                "value": { "type": "flow", "path": "g/all/untagged_subflow", "input_transforms": {} }
            }, {
                "id": "tagged_sub",
                "value": { "type": "flow", "path": "g/all/tagged_subflow", "input_transforms": {} }
            }]
        }
    });
    // The flow cache is process-wide and keyed by version and node ids, which every test database
    // numbers from the same start: move ours out of the way of flows deployed by concurrent tests.
    for table in ["flow_version", "flow_node"] {
        sqlx::query(&format!(
            "SELECT setval(pg_get_serial_sequence('{table}', 'id'), 7316000)"
        ))
        .execute(&db)
        .await?;
    }
    let mut completed = listen_for_completed_jobs(&db).await;
    for flow in [
        subflow("g/all/untagged_subflow", None, "own_tag"),
        subflow("g/all/tagged_subflow", Some("python3"), "pinned"),
        caller,
    ] {
        client
            .post(format!(
                "http://localhost:{port}/api/w/test-workspace/flows/create"
            ))
            .bearer_auth("SECRET_TOKEN")
            .json(&flow)
            .send()
            .await?
            .error_for_status()?;
        let deployment = in_test_worker(&db, completed.next(), port).await.unwrap();
        let deployed = completed_job(deployment, &db).await;
        assert!(deployed.success, "{:?}", deployed.result);
    }

    let job_id = client
        .post(format!(
            "http://localhost:{port}/api/w/test-workspace/jobs/run/f/g/all/preserving_caller"
        ))
        .bearer_auth("SECRET_TOKEN")
        .json(&json!({}))
        .send()
        .await?
        .error_for_status()?
        .text()
        .await?
        .parse::<Uuid>()?;
    in_test_worker(&db, completed.find(&job_id), port).await;
    let job = completed_job(job_id, &db).await;
    assert!(job.success, "{:?}", job.result);
    let tags = sqlx::query_as::<_, (String, String)>(
        "WITH RECURSIVE descendants AS (
            SELECT id FROM v2_job WHERE id = $1
            UNION ALL
            SELECT child.id FROM v2_job child JOIN descendants ON child.parent_job = descendants.id
        )
        SELECT DISTINCT flow_step_id, tag FROM v2_job
        WHERE id IN (SELECT id FROM descendants)
        AND flow_step_id <> ''
        ORDER BY flow_step_id, tag",
    )
    .bind(job_id)
    .fetch_all(&db)
    .await?;
    assert_eq!(
        tags,
        [
            ("own_tag", "bun"),
            ("own_tag_untagged", "python3"),
            ("pinned", "python3"),
            ("pinned_untagged", "python3"),
            ("sub", "python3"),
            ("tagged_sub", "python3"),
        ]
        .map(|(step, tag)| (step.to_owned(), tag.to_owned()))
        .to_vec()
    );
    Ok(())
}

/// A subflow step's `tag_override` is the subflow's tag, which its untagged steps inherit; a
/// dynamic one left `null` falls back to the subflow's default.
#[sqlx::test(fixtures("base"))]
#[serial]
async fn test_subflow_step_tag_override(db: Pool<Postgres>) -> anyhow::Result<()> {
    use futures::StreamExt;
    let _tags = AllowedStepTags::new(&["bun", "python3"]);

    initialize_tracing().await;
    let server = ApiServer::start(db.clone()).await?;
    let port = server.addr.port();
    let client = reqwest::Client::new();
    let subflow = json!({
        "path": "g/all/overridden_subflow", "summary": "", "description": "",
        "schema": { "type": "object", "properties": {}, "required": [] },
        "value": {
            "modules": [{
                "id": "inner",
                "value": {
                    "type": "rawscript", "language": "bun", "lock": "",
                    "content": "export function main() { return 1; }",
                    "input_transforms": {}
                }
            }]
        }
    });
    let caller = json!({
        "path": "g/all/overriding_caller", "summary": "", "description": "",
        "schema": { "type": "object", "properties": {}, "required": [] },
        "value": {
            "modules": [{
                "id": "sub",
                "value": {
                    "type": "flow", "path": "g/all/overridden_subflow", "input_transforms": {},
                    "tag_override": "$flow_expr[flow_input.wt]"
                }
            }]
        }
    });
    // The flow cache is process-wide and keyed by version and node ids, which every test database
    // numbers from the same start: move ours out of the way of flows deployed by concurrent tests.
    for table in ["flow_version", "flow_node"] {
        sqlx::query(&format!(
            "SELECT setval(pg_get_serial_sequence('{table}', 'id'), 7317000)"
        ))
        .execute(&db)
        .await?;
    }
    let mut completed = listen_for_completed_jobs(&db).await;
    for flow in [subflow, caller] {
        client
            .post(format!(
                "http://localhost:{port}/api/w/test-workspace/flows/create"
            ))
            .bearer_auth("SECRET_TOKEN")
            .json(&flow)
            .send()
            .await?
            .error_for_status()?;
        let deployment = in_test_worker(&db, completed.next(), port).await.unwrap();
        let deployed = completed_job(deployment, &db).await;
        assert!(deployed.success, "{:?}", deployed.result);
    }

    for (wt, sub_tag, inner_tag) in [
        (json!("python3"), "python3", "python3"),
        (json!(null), "flow", "bun"),
    ] {
        let job_id = client
            .post(format!(
                "http://localhost:{port}/api/w/test-workspace/jobs/run/f/g/all/overriding_caller"
            ))
            .bearer_auth("SECRET_TOKEN")
            .json(&json!({ "wt": wt }))
            .send()
            .await?
            .error_for_status()?
            .text()
            .await?
            .parse::<Uuid>()?;
        in_test_worker(&db, completed.by_ref().find(&job_id), port).await;
        let job = completed_job(job_id, &db).await;
        assert!(job.success, "{:?}", job.result);
        let tags = sqlx::query_as::<_, (String, String)>(
            "WITH RECURSIVE descendants AS (
                SELECT id FROM v2_job WHERE id = $1
                UNION ALL
                SELECT child.id FROM v2_job child JOIN descendants ON child.parent_job = descendants.id
            )
            SELECT flow_step_id, tag FROM v2_job
            WHERE id IN (SELECT id FROM descendants) AND flow_step_id <> ''
            ORDER BY flow_step_id",
        )
        .bind(job_id)
        .fetch_all(&db)
        .await?;
        assert_eq!(
            tags,
            [("inner", inner_tag), ("sub", sub_tag)]
                .map(|(step, tag)| (step.to_owned(), tag.to_owned()))
                .to_vec(),
            "wt = {wt}"
        );
    }
    Ok(())
}

#[cfg(feature = "deno_core")]
#[sqlx::test(fixtures("base"))]

async fn test_complex_flow_restart(db: Pool<Postgres>) -> anyhow::Result<()> {
    initialize_tracing().await;
    let server = ApiServer::start(db.clone()).await?;
    let port = server.addr.port();

    let flow: FlowValue = serde_json::from_value(json!({
        "modules": [
            {
                "id": "a",
                "value": {
                    "type": "rawscript",
                    "language": "go",
                    "content": "package inner\nimport (\n\t\"fmt\"\n\t\"math/rand\"\n)\nfunc main(max int) (interface{}, error) {\n\tresult := rand.Intn(max) + 1\n\tfmt.Printf(\"Number generated: '%d'\", result)\n\treturn result, nil\n}",
                    "input_transforms": {
                        "max": {
                            "type": "static",
                            "value": json!(20),
                        },
                    }
                },
                "summary": "Generate random number in [1, 20]"
            },
            {
                "id": "b",
                "value":
                {
                    "type": "branchall",
                    "branches":
                    [
                        {
                            "modules":
                            [
                                {
                                    "id": "d",
                                    "value":
                                    {
                                        "type": "branchone",
                                        "default":
                                        [
                                            {
                                                "id": "f",
                                                "value":
                                                {
                                                    "type": "rawscript",
                                                    "content": "package inner\nimport \"math/rand\"\nfunc main(x int) (interface{}, error) {\n\treturn rand.Intn(x) + 1, nil\n}",
                                                    "language": "go",
                                                    "input_transforms":
                                                    {
                                                        "x":
                                                        {
                                                            "expr": "results.a",
                                                            "type": "javascript"
                                                        }
                                                    }
                                                },
                                                "summary": "Rand N in [1; x]"
                                            }
                                        ],
                                        "branches":
                                        [
                                            {
                                                "expr": "results.a < flow_input.max / 2",
                                                "modules":
                                                [
                                                    {
                                                        "id": "e",
                                                        "value":
                                                        {
                                                            "type": "rawscript",
                                                            "content": "package inner\nimport \"math/rand\"\nfunc main(x int) (interface{}, error) {\n\treturn rand.Intn(x * 2) + 1, nil\n}\n",
                                                            "language": "go",
                                                            "input_transforms":
                                                            {
                                                                "x":
                                                                {
                                                                    "expr": "results.a",
                                                                    "type": "javascript"
                                                                }
                                                            }
                                                        },
                                                        "summary": "Rand N in [1; x*2]"
                                                    }
                                                ],
                                                "summary": "N in first half"
                                            }
                                        ]
                                    },
                                    "summary": ""
                                }
                            ],
                            "summary": "Process x",
                            "parallel": true,
                            "skip_failure": false
                        },
                        {
                            "modules":
                            [
                                {
                                    "id": "c",
                                    "value":
                                    {
                                        "type": "rawscript",
                                        "content": "package inner\nfunc main(x int) (interface{}, error) {\n\treturn x, nil\n}",
                                        "language": "go",
                                        "input_transforms":
                                        {
                                            "x":
                                            {
                                                "expr": "results.a",
                                                "type": "javascript"
                                            }
                                        }
                                    },
                                    "summary": "Identity"
                                }
                            ],
                            "summary": "Do nothing",
                            "parallel": true,
                            "skip_failure": false
                        }
                    ],
                    "parallel": false
                },
                "summary": ""
            },
            {
                "id": "g",
                "value":
                {
                    "tag": "",
                    "type": "rawscript",
                    "content": "package inner\nimport \"fmt\"\nfunc main(x []int) (interface{}, error) {\n\tfmt.Printf(\"Results: %v\", x)\n\treturn x, nil\n}\n",
                    "language": "go",
                    "input_transforms":
                    {
                        "x":
                        {
                            "expr": "results.b",
                            "type": "javascript"
                        }
                    }
                },
                "summary": "Print results - This will get the results from the prior step directly"
            },
            {
                "id": "h",
                "value":
                {
                    "tag": "",
                    "type": "rawscript",
                    "content": "package inner\nimport (\n\t\"fmt\"\n\t\"slices\"\n)\nfunc main(x []int) (interface{}, error) {\n\tresult := slices.Max(x)\n\tfmt.Printf(\"Result is %d\", result)\n\treturn result, nil\n}",
                    "language": "go",
                    "input_transforms":
                    {
                        "x":
                        {
                            "expr": "results.b",
                            "type": "javascript"
                        }
                    }
                },
                "summary": "Choose max - this will get results.b querying get_result_by_id on the backend"
            }
        ],
    }))
    .unwrap();

    let first_run_result =
        RunJob::from(JobPayload::RawFlow { value: flow.clone(), path: None, restarted_from: None })
            .run_until_complete(&db, false, port)
            .await;

    let restarted_flow_result = RunJob::from(JobPayload::RawFlow {
        value: flow.clone(),
        path: None,
        restarted_from: Some(RestartedFrom {
            flow_job_id: first_run_result.id,
            step_id: "h".to_owned(),
            branch_or_iteration_n: None,
            flow_version: None,
            ..Default::default()
        }),
    })
    .run_until_complete(&db, false, port)
    .await;

    let first_run_result_int =
        serde_json::from_value::<i32>(first_run_result.json_result().unwrap())
            .expect("first_run_result was not an int");
    let restarted_flow_result_int =
        serde_json::from_value::<i32>(restarted_flow_result.json_result().unwrap())
            .expect("restarted_flow_result was not an int");
    assert_eq!(first_run_result_int, restarted_flow_result_int);
    Ok(())
}

#[sqlx::test(fixtures("base"))]
async fn test_rust_client(db: Pool<Postgres>) -> anyhow::Result<()> {
    initialize_tracing().await;
    let server = ApiServer::start(db.clone()).await?;
    let port = server.addr.port();

    windmill_api_client::create_client(
        &format!("http://localhost:{port}"),
        "SECRET_TOKEN".to_string(),
    )
    .list_workspaces()
    .await
    .unwrap();
    Ok(())
}

#[cfg(all(feature = "enterprise", feature = "private"))]
#[sqlx::test(fixtures("base", "schedule"))]
async fn test_script_schedule_handlers(db: Pool<Postgres>) -> anyhow::Result<()> {
    initialize_tracing().await;
    let server = ApiServer::start(db.clone()).await?;
    let port = server.addr.port();

    let client = windmill_api_client::create_client(
        &format!("http://localhost:{port}"),
        "SECRET_TOKEN".to_string(),
    );

    let mut args = std::collections::HashMap::new();
    args.insert("fail".to_string(), json!(true));

    let now = chrono::Utc::now();
    // add 5 seconds to now
    let then = now
        .checked_add_signed(chrono::Duration::try_seconds(5).unwrap())
        .unwrap();

    let schedule = NewSchedule {
        args: ScriptArgs::from(args),
        enabled: Some(true),
        is_flow: false,
        on_failure: Some("script/f/system/schedule_error_handler".to_string()),
        on_failure_times: None,
        on_failure_exact: None,
        on_failure_extra_args: None,
        on_recovery: Some("script/f/system/schedule_recovery_handler".to_string()),
        on_recovery_times: None,
        on_recovery_extra_args: None,
        on_success: None,
        on_success_extra_args: None,
        path: "f/system/failing_script_schedule".to_string(),
        script_path: "f/system/failing_script".to_string(),
        timezone: "UTC".to_string(),
        schedule: format!("{} {} * * * *", then.second(), then.minute()).to_string(),
        ws_error_handler_muted: None,
        retry: None,
        no_flow_overlap: None,
        summary: None,
        tag: None,
        cron_version: None,
        description: None,
    };

    let _ = client.create_schedule("test-workspace", &schedule).await;

    let mut str = listen_for_completed_jobs(&db).await;

    let db2 = db.clone();
    in_test_worker(
        &db,
        async move {
            str.next().await; // completed error job

            let uuid = timeout(Duration::from_millis(5000), str.next()).await; // error handler

            if uuid.is_err() {
                panic!("schedule error handler was not run within 5 s");
            }

            let uuid = uuid.unwrap().unwrap();

            let completed_job = sqlx::query!(
                "SELECT runnable_path as script_path FROM v2_job WHERE id = $1",
                uuid
            )
            .fetch_one(&db2)
            .await
            .unwrap();

            if completed_job.script_path.is_none()
                || completed_job.script_path != Some("f/system/schedule_error_handler".to_string())
            {
                panic!(
                    "a script was run after main job execution but was not schedule error handler"
                );
            }

            let (handler_permissioned_as, schedule_permissioned_as): (String, String) =
                sqlx::query_as(
                    "SELECT j.permissioned_as, s.permissioned_as FROM v2_job j, schedule s
                    WHERE j.id = $1 AND s.workspace_id = j.workspace_id
                    AND s.path = 'f/system/failing_script_schedule'",
                )
                .bind(uuid)
                .fetch_one(&db2)
                .await
                .unwrap();
            assert_eq!(handler_permissioned_as, schedule_permissioned_as);
        },
        port,
    )
    .await;

    let mut args = std::collections::HashMap::new();
    args.insert("fail".to_string(), json!(false));
    let now = chrono::Utc::now();
    let then = now
        .checked_add_signed(chrono::Duration::try_seconds(5).unwrap())
        .unwrap();
    client
        .update_schedule(
            "test-workspace",
            "f/system/failing_script_schedule",
            &EditSchedule {
                args: ScriptArgs::from(args),
                on_failure: Some("script/f/system/schedule_error_handler".to_string()),
                on_failure_times: None,
                on_failure_exact: None,
                on_failure_extra_args: None,
                on_recovery: Some("script/f/system/schedule_recovery_handler".to_string()),
                on_recovery_times: None,
                on_recovery_extra_args: None,
                on_success: None,
                on_success_extra_args: None,
                timezone: "UTC".to_string(),
                schedule: format!("{} {} * * * *", then.second(), then.minute()).to_string(),
                ws_error_handler_muted: None,
                retry: None,
                summary: None,
                no_flow_overlap: None,
                tag: None,
                cron_version: None,
                description: None,
            },
        )
        .await
        .unwrap();

    let mut str = listen_for_completed_jobs(&db).await;

    let db2 = db.clone();
    in_test_worker(
        &db,
        async move {
            str.next().await; // completed working job
            let uuid = timeout(Duration::from_millis(5000), str.next()).await; // recovery handler

            if uuid.is_err() {
                panic!("schedule recovery handler was not run within 5 s");
            }

            let uuid = uuid.unwrap().unwrap();

            let completed_job =
                sqlx::query!("SELECT runnable_path as script_path FROM v2_job WHERE id = $1", uuid)
                    .fetch_one(&db2)
                    .await
                    .unwrap();

            if completed_job.script_path.is_none()
                || completed_job.script_path
                    != Some("f/system/schedule_recovery_handler".to_string())
            {
                panic!("a script was run after main job execution but was not schedule recovery handler");
            }
        },
        port,
    )
    .await;

    Ok(())
}

#[cfg(all(feature = "enterprise", feature = "private"))]
#[sqlx::test(fixtures("base", "schedule"))]
async fn test_flow_schedule_handlers(db: Pool<Postgres>) -> anyhow::Result<()> {
    initialize_tracing().await;
    let server = ApiServer::start(db.clone()).await?;
    let port = server.addr.port();

    let client = windmill_api_client::create_client(
        &format!("http://localhost:{port}"),
        "SECRET_TOKEN".to_string(),
    );

    let mut args = std::collections::HashMap::new();
    args.insert("fail".to_string(), json!(true));

    let now = chrono::Utc::now();
    // add 5 seconds to now
    let then = now
        .checked_add_signed(chrono::Duration::try_seconds(5).unwrap())
        .unwrap();

    let schedule = NewSchedule {
        args: ScriptArgs::from(args),
        enabled: Some(true),
        is_flow: true,
        on_failure: Some("script/f/system/schedule_error_handler".to_string()),
        on_failure_times: None,
        on_failure_exact: None,
        on_failure_extra_args: None,
        on_recovery: Some("script/f/system/schedule_recovery_handler".to_string()),
        on_recovery_times: None,
        on_recovery_extra_args: None,
        on_success: None,
        on_success_extra_args: None,
        path: "f/system/failing_flow_schedule".to_string(),
        script_path: "f/system/failing_flow".to_string(),
        timezone: "UTC".to_string(),
        schedule: format!("{} {} * * * *", then.second(), then.minute()).to_string(),
        ws_error_handler_muted: None,
        retry: None,
        no_flow_overlap: None,
        summary: None,
        tag: None,
        cron_version: None,
        description: None,
    };

    let _ = client.create_schedule("test-workspace", &schedule).await;

    let mut str = listen_for_completed_jobs(&db).await;

    let db2 = db.clone();
    in_test_worker(
        &db,
        async move {
            str.next().await; // completed error step
            str.next().await; // completed error flow

            let uuid = timeout(Duration::from_millis(5000), str.next()).await; // error handler

            if uuid.is_err() {
                panic!("schedule error handler was not run within 5 s");
            }

            let uuid = uuid.unwrap().unwrap();

            let completed_job = sqlx::query!(
                "SELECT runnable_path as script_path FROM v2_job WHERE id = $1",
                uuid
            )
            .fetch_one(&db2)
            .await
            .unwrap();

            if completed_job.script_path.is_none()
                || completed_job.script_path != Some("f/system/schedule_error_handler".to_string())
            {
                panic!(
                    "a script was run after main job execution but was not schedule error handler"
                );
            }
        },
        port,
    )
    .await;

    let mut args = std::collections::HashMap::new();
    args.insert("fail".to_string(), json!(false));
    let now = chrono::Utc::now();
    let then = now
        .checked_add_signed(chrono::Duration::try_seconds(5).unwrap())
        .unwrap();
    client
        .update_schedule(
            "test-workspace",
            "f/system/failing_flow_schedule",
            &EditSchedule {
                args: ScriptArgs::from(args),
                on_failure: Some("script/f/system/schedule_error_handler".to_string()),
                on_failure_times: None,
                on_failure_exact: None,
                on_failure_extra_args: None,
                on_recovery: Some("script/f/system/schedule_recovery_handler".to_string()),
                on_recovery_times: None,
                on_recovery_extra_args: None,
                on_success: None,
                on_success_extra_args: None,
                timezone: "UTC".to_string(),
                schedule: format!("{} {} * * * *", then.second(), then.minute()).to_string(),
                ws_error_handler_muted: None,
                retry: None,
                summary: None,
                no_flow_overlap: None,
                tag: None,
                cron_version: None,
                description: None,
            },
        )
        .await
        .unwrap();

    let mut str = listen_for_completed_jobs(&db).await;

    let db2 = db.clone();
    in_test_worker(
        &db,
        async move {
            str.next().await; // completed working step
            str.next().await; // completed working flow
            let uuid = timeout(Duration::from_millis(5000), str.next()).await; // recovery handler

            if uuid.is_err() {
                panic!("schedule recovery handler was not run within 5 s");
            }

            let uuid = uuid.unwrap().unwrap();

            let completed_job =
                sqlx::query!("SELECT runnable_path as script_path FROM v2_job WHERE id = $1", uuid)
                    .fetch_one(&db2)
                    .await
                    .unwrap();

            if completed_job.script_path.is_none()
                || completed_job.script_path
                    != Some("f/system/schedule_recovery_handler".to_string())
            {
                panic!("a script was run after main job execution but was not schedule recovery handler");
            }
        },
        port,
    )
    .await;

    Ok(())
}

#[sqlx::test(fixtures("base", "relative_deno"))]
async fn test_relative_imports_deno(db: Pool<Postgres>) -> anyhow::Result<()> {
    let content = r#"
import { main as test1 } from "/f/system/same_folder_script.ts";
import { main as test2 } from "./same_folder_script.ts";
import { main as test3 } from "/f/system_relative/different_folder_script.ts";
import { main as test4 } from "../system_relative/different_folder_script.ts";

export async function main() {
  return [test1(), test2(), test3(), test4()];
}
"#
    .to_string();

    run_deployed_relative_imports(&db, content.clone(), ScriptLang::Deno).await?;
    run_preview_relative_imports(&db, content, ScriptLang::Deno).await?;
    Ok(())
}

#[sqlx::test(fixtures("base", "relative_deno"))]
async fn test_nested_imports_deno(db: Pool<Postgres>) -> anyhow::Result<()> {
    let content = r#"
import { main as test } from "/f/system_relative/nested_script.ts";

export async function main() {
  return test();
}
"#
    .to_string();

    run_deployed_relative_imports(&db, content.clone(), ScriptLang::Deno).await?;
    run_preview_relative_imports(&db, content, ScriptLang::Deno).await?;
    Ok(())
}

#[sqlx::test(fixtures("base", "result_format"))]
async fn test_result_format(db: Pool<Postgres>) -> anyhow::Result<()> {
    let ordered_result_job_id = "1eecb96a-c8b0-4a3d-b1b6-087878c55e41";

    set_jwt_secret().await;

    let server = ApiServer::start(db.clone()).await?;

    let port = server.addr.port();

    let token = windmill_common::auth::create_token_for_owner(
        &db,
        "test-workspace",
        "u/test-user",
        "",
        100,
        "",
        &windmill_test_utils::queued_job_id(&db).await,
        None,
        None,
    )
    .await
    .unwrap();

    #[derive(Debug, Deserialize)]
    struct JobResponse {
        result: Option<Box<serde_json::value::RawValue>>,
    }

    async fn get_result<T: DeserializeOwned>(url: String) -> T {
        reqwest::get(url)
            .await
            .unwrap()
            .error_for_status()
            .unwrap()
            .json()
            .await
            .unwrap()
    }

    let correct_result = r#"[{"b":"first","a":"second"}]"#;

    let job_response: JobResponse = get_result(format!("http://localhost:{port}/api/w/test-workspace/jobs_u/get/{ordered_result_job_id}?token={token}&no_logs=true")).await;
    assert_eq!(job_response.result.unwrap().get(), correct_result);

    let job_response: JobResponse = get_result(format!("http://localhost:{port}/api/w/test-workspace/jobs_u/completed/get_result_maybe/{ordered_result_job_id}?token={token}&no_logs=true")).await;
    assert_eq!(job_response.result.unwrap().get(), correct_result);

    let job_result: Box<serde_json::value::RawValue> = get_result(format!("http://localhost:{port}/api/w/test-workspace/jobs_u/completed/get_result/{ordered_result_job_id}?token={token}&no_logs=true")).await;
    assert_eq!(job_result.get(), correct_result);

    let response = windmill_api::jobs::run_wait_result(
        &db,
        Uuid::parse_str(ordered_result_job_id).unwrap(),
        "test-workspace",
        None,
        false,
        "test-user",
    )
    .await
    .unwrap();
    let result: Box<serde_json::value::RawValue> = serde_json::from_slice(
        &axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap(),
    )
    .unwrap();
    assert_eq!(result.get(), correct_result);
    Ok(())
}

#[sqlx::test(fixtures("base"))]
async fn test_job_labels(db: Pool<Postgres>) -> anyhow::Result<()> {
    initialize_tracing().await;
    let server = ApiServer::start(db.clone()).await?;
    let port = server.addr.port();

    let db = &db;
    let test = |original_labels: &'static [&'static str]| async move {
        let job = RunJob::from(JobPayload::RawFlow {
            value: serde_json::from_value(json!({
                "modules": [{
                    "id": "a",
                    "value": {
                        "type": "rawscript",
                        "content": r#"export function main(world: string) {
                        const greet = `Hello ${world}!`;
                        console.log(greet)
                        return { greet, wm_labels: ["yolo", "greet", "greet", world] };
                    }"#,
                        "language": "bun",
                        "input_transforms": {
                            "world": { "type": "javascript", "expr": "flow_input.world" }
                        }
                    }
                }],
                "schema": {
                    "$schema": "https://json-schema.org/draft/2020-12/schema",
                    "properties": { "world": { "type": "string" } },
                    "type": "object",
                    "order": [ "world" ]
                }
            }))
            .unwrap(),
            path: None,
            restarted_from: None,
        })
        .arg("world", json!("you"))
        .run_until_complete_with(db, false, port, |id| async move {
            sqlx::query!(
                "UPDATE v2_job SET labels = $2 WHERE id = $1 AND $2::TEXT[] IS NOT NULL",
                id,
                original_labels as &[&str],
            )
            .execute(db)
            .await
            .unwrap();
        })
        .await;

        let result = job.json_result().unwrap();
        assert_eq!(result.get("greet"), Some(&json!("Hello you!")));
        let labels = sqlx::query_scalar!("SELECT labels FROM v2_job WHERE id = $1", job.id)
            .fetch_one(db)
            .await
            .unwrap();
        let mut expected_labels = original_labels
            .iter()
            .chain(&["yolo", "greet", "you"])
            .map(ToString::to_string)
            .collect::<Vec<_>>();
        expected_labels.sort();
        assert_eq!(labels, Some(expected_labels));
    };
    test(&[]).await;
    test(&["z", "a", "x"]).await;
    Ok(())
}

#[cfg(feature = "python")]
const WORKFLOW_AS_CODE: &str = r#"
from wmill import task

import pandas as pd
import numpy as np

@task()
def heavy_compute(n: int):
    df = pd.DataFrame(np.random.randn(100, 4), columns=list('ABCD'))
    return df.sum().sum()

@task
def send_result(res: int, email: str):
    print(f"Sending result {res} to {email}")
    return "OK"

def main(n: int):
    l = []
    for i in range(n):
        l.append(heavy_compute(i))
    print(l)
    return [send_result(sum(l), "example@example.com"), n]


"#;

#[cfg(feature = "python")]
#[sqlx::test(fixtures("base", "hello"))]
async fn test_workflow_as_code(db: Pool<Postgres>) -> anyhow::Result<()> {
    initialize_tracing().await;
    let server = ApiServer::start(db.clone()).await?;
    let port = server.addr.port();

    // workflow as code require at least 2 workers:
    let db = &db;
    in_test_worker(
        db,
        async move {
            let job = Box::pin(
                RunJob::from(JobPayload::Code(RawCode {
                    language: ScriptLang::Python3,
                    content: WORKFLOW_AS_CODE.into(),
                    tag: None,
                    ..RawCode::default()
                }))
                .arg("n", json!(3))
                .run_until_complete(db, false, port),
            )
            .await;

            assert_eq!(job.json_result().unwrap(), json!(["OK", 3]));

            let workflow_as_code_status = sqlx::query_scalar!(
                "SELECT workflow_as_code_status FROM v2_job_completed WHERE id = $1",
                job.id
            )
            .fetch_one(db)
            .await
            .unwrap()
            .unwrap();

            #[derive(Deserialize)]
            #[allow(dead_code)]
            struct WorkflowJobStatus {
                name: String,
                started_at: String,
                scheduled_for: String,
                duration_ms: i64,
            }

            let workflow_as_code_status: std::collections::HashMap<String, WorkflowJobStatus> =
                serde_json::from_value(workflow_as_code_status).unwrap();

            let uuids = sqlx::query_scalar!("SELECT id FROM v2_job WHERE parent_job = $1", job.id)
                .fetch_all(db)
                .await
                .unwrap();

            assert_eq!(uuids.len(), 4);
            for uuid in uuids {
                let status = workflow_as_code_status.get(&uuid.to_string());
                assert!(status.is_some());
                assert!(
                    status.unwrap().name == "send_result"
                        || status.unwrap().name == "heavy_compute"
                );
            }
        },
        port,
    )
    .await;
    Ok(())
}

#[cfg(feature = "duckdb")]
#[sqlx::test(fixtures("base"))]
async fn test_duckdb_ffi(db: Pool<Postgres>) -> anyhow::Result<()> {
    initialize_tracing().await;

    let server = ApiServer::start(db.clone()).await?;

    let content = "-- result_collection=last_statement_first_row_scalar\nSELECT 'Hello world!';";

    let flow: FlowValue = serde_json::from_value(serde_json::json!({
        "modules": [{
            "value": {
                "type": "rawscript",
                "language": "duckdb",
                "content": content,
            },
        }],
    }))
    .unwrap();

    let result =
        RunJob::from(JobPayload::RawFlow { value: flow.clone(), path: None, restarted_from: None })
            .run_until_complete(&db, false, server.addr.port())
            .await
            .json_result()
            .unwrap();
    assert_eq!(result, serde_json::json!("Hello world!"));
    Ok(())
}

/// Test that flow substeps with tags that are not available for the workspace fail.
/// This validates that `check_tag_available_for_push` is properly called
/// when pushing jobs from worker_flow.
#[sqlx::test(fixtures("base"))]
#[serial]
async fn test_flow_substep_tag_availability_check(db: Pool<Postgres>) -> anyhow::Result<()> {
    use windmill_common::worker::{
        CustomTags, SpecificTagData, SpecificTagType, WorkspaceMatcher, CUSTOM_TAGS_PER_WORKSPACE,
    };

    initialize_tracing().await;

    let server = ApiServer::start(db.clone()).await?;

    // Set up a restricted tag that is only available to "other-workspace" (not "test-workspace")
    CUSTOM_TAGS_PER_WORKSPACE.store(std::sync::Arc::new(CustomTags {
        global: vec![],
        specific: std::collections::HashMap::from([(
            "restricted-tag".to_string(),
            SpecificTagData {
                tag_type: SpecificTagType::NoneExcept,
                workspaces: vec![WorkspaceMatcher {
                    id: "other-workspace".to_string(),
                    include_forks: false,
                }],
            },
        )]),
    }));

    // Create a flow with a substep that uses the restricted tag
    let flow: FlowValue = serde_json::from_value(serde_json::json!({
        "modules": [{
            "id": "a",
            "value": {
                "type": "rawscript",
                "language": "bun",
                "content": "export function main() { return 42; }",
                "tag": "restricted-tag",
            },
        }],
    }))
    .unwrap();

    let result =
        RunJob::from(JobPayload::RawFlow { value: flow.clone(), path: None, restarted_from: None })
            .as_user("test-user-2", "test2@windmill.dev")
            .run_until_complete(&db, false, server.addr.port())
            .await;

    // The flow should fail because the tag is not available for test-workspace
    assert!(
        !result.success,
        "Flow should have failed due to unavailable tag"
    );

    let result_json = result.json_result();
    assert!(result_json.is_some(), "Result should have error details");

    let error_result = result_json.unwrap();
    let error_message = error_result["error"]["message"].as_str().unwrap_or("");

    // Verify the error is about tag availability
    assert!(
        error_message.contains("restricted-tag") || error_message.contains("tag"),
        "Error message should mention the tag issue: {}",
        error_message
    );

    // A superadmin run identity, even one that is a member, does not lift a step's tag: a
    // workspace admin can set it, and add the superadmin as a member.
    let result =
        RunJob::from(JobPayload::RawFlow { value: flow.clone(), path: None, restarted_from: None })
            .as_user("test-user", "test@windmill.dev")
            .run_until_complete(&db, false, server.addr.port())
            .await;
    assert!(
        !result.success,
        "a superadmin run identity must not lift the step's tag"
    );
    let error_result = result.json_result().unwrap();
    let error_message = error_result["error"]["message"].as_str().unwrap_or("");
    assert!(
        error_message.contains("Only a superadmin running a job directly"),
        "the refusal should say why: {error_message}"
    );

    // Clean up: reset custom tags
    CUSTOM_TAGS_PER_WORKSPACE.store(std::sync::Arc::new(CustomTags::default()));

    Ok(())
}

/// A step's `$flow_expr[...]` tag is checked on the queue it resolves to, not on its text: the
/// custom tags list `bun` alone, which admits the step resolving to it and refuses the one that
/// lands elsewhere.
#[cfg(feature = "deno_core")]
#[sqlx::test(fixtures("base"))]
#[serial]
async fn test_flow_substep_tag_checked_on_resolved_value(db: Pool<Postgres>) -> anyhow::Result<()> {
    use windmill_common::worker::{CustomTags, CUSTOM_TAGS_PER_WORKSPACE};

    initialize_tracing().await;
    let server = ApiServer::start(db.clone()).await?;

    CUSTOM_TAGS_PER_WORKSPACE.store(std::sync::Arc::new(CustomTags::from(vec![
        "bun".to_string()
    ])));

    let step = |id: &str, tag: Option<&str>| {
        json!({
            "id": id,
            "value": {
                "type": "rawscript",
                "language": "bun",
                "content": "export function main() { return { lang: 'bun' } }",
                "tag": tag,
            },
        })
    };
    let flow: FlowValue = serde_json::from_value(json!({
        "modules": [
            step("a", None),
            step("b", Some("$flow_expr[results.a.lang]")),
            step("c", Some("$flow_expr[results.a.lang]-gpu")),
        ],
    }))?;

    // A non-superadmin, so the custom tags apply.
    let job = RunJob::from(JobPayload::RawFlow { value: flow, path: None, restarted_from: None })
        .as_user("test-user-2", "test2@windmill.dev")
        .run_until_complete(&db, false, server.addr.port())
        .await;
    CUSTOM_TAGS_PER_WORKSPACE.store(std::sync::Arc::new(CustomTags::default()));

    let b_tag = sqlx::query_scalar::<_, String>(
        "SELECT tag FROM v2_job WHERE parent_job = $1 AND flow_step_id = 'b'",
    )
    .bind(job.id)
    .fetch_one(&db)
    .await?;
    assert_eq!(b_tag, "bun");

    assert!(!job.success);
    let result = job.json_result().unwrap();
    let message = result["error"]["message"].as_str().unwrap_or_default();
    assert!(
        message.contains("(resolved to bun-gpu) is not included in the allowed CUSTOM_TAGS"),
        "got {result:?}"
    );

    Ok(())
}

/// A flow whose preprocessor runs lands on its tag filled in from the preprocessor's output, so
/// running it judges the tag as written: even raw args that fill it in to a listed tag do not
/// admit a template nobody listed.
#[cfg(feature = "deno_core")]
#[sqlx::test(fixtures("base", "hello"))]
#[serial]
async fn test_flow_tag_judged_as_written_before_preprocessor(
    db: Pool<Postgres>,
) -> anyhow::Result<()> {
    use windmill_common::worker::{CustomTags, CUSTOM_TAGS_PER_WORKSPACE};

    initialize_tracing().await;
    let server = ApiServer::start(db.clone()).await?;
    let port = server.addr.port();

    let set_flow_tag = |tag: &'static str| {
        let db = db.clone();
        async move {
            sqlx::query("UPDATE flow SET tag = $1 WHERE path = 'f/system/hello_with_preprocessor'")
                .bind(tag)
                .execute(&db)
                .await?;
            // Flow info is cached per version, which a real redeploy would bump.
            windmill_common::FLOW_INFO_CACHE
                .remove(&("test-workspace".to_string(), 1443253234253456));
            anyhow::Ok(())
        }
    };
    // As a non-superadmin, so the custom tags apply.
    let run_as_user = |entries: &[&str], query: &str| {
        CUSTOM_TAGS_PER_WORKSPACE.store(std::sync::Arc::new(CustomTags::from(
            entries.iter().map(|e| e.to_string()).collect(),
        )));
        reqwest::Client::new()
            .post(format!(
                "http://localhost:{port}/api/w/test-workspace/jobs/run/f/f/system/hello_with_preprocessor{query}"
            ))
            .bearer_auth("SECRET_TOKEN_2")
            .json(&json!({ "foo": "bar" }))
            .send()
    };

    sqlx::query(
        "UPDATE flow SET extra_perms = '{\"u/test-user-2\": false}'
         WHERE path = 'f/system/hello_with_preprocessor'",
    )
    .execute(&db)
    .await?;
    set_flow_tag("pp-$args[foo]").await?;
    let refused = run_as_user(&["pp-bar"], "").await?;
    let refused_status = refused.status();
    let refused_body = refused.text().await?;
    // `push` drops a `?tag=` of such a flow, so it does not stand in for the flow's own tag.
    let overridden = run_as_user(&["pp-bar"], "?tag=pp-bar").await?.status();
    let admitted = run_as_user(&["pp-$args[foo]"], "").await?.status();
    // A tag the preprocessor cannot change is known now, so patterns apply to it.
    set_flow_tag("pp-large").await?;
    let static_admitted = run_as_user(&["pp-$args[size]"], "").await?.status();

    // Nothing a flow's tag can read resolves `$flow_expr[...]`, so the flow keeps its tag.
    set_flow_tag("$flow_expr[flow_input.foo]").await?;
    CUSTOM_TAGS_PER_WORKSPACE.store(std::sync::Arc::new(CustomTags::default()));
    let unresolvable = RunJob::from(JobPayload::Flow {
        path: "f/system/hello_with_preprocessor".to_string(),
        dedicated_worker: None,
        apply_preprocessor: true,
        version: 1443253234253456,
        labels: None,
        job_token_scopes: None,
    })
    .as_user("test-user-2", "test2@windmill.dev")
    .run_until_complete(&db, false, port)
    .await;

    assert_eq!(refused_status, 400, "got {refused_body}");
    assert!(
        refused_body.contains("Tag pp-$args[foo] is not included"),
        "got {refused_body}"
    );
    assert_eq!(overridden, 400);
    assert!(admitted.is_success(), "got {admitted}");
    assert!(static_admitted.is_success(), "got {static_admitted}");

    assert!(unresolvable.success, "got {:?}", unresolvable.json_result());
    let tag = sqlx::query_scalar::<_, String>("SELECT tag FROM v2_job WHERE id = $1")
        .bind(unresolvable.id)
        .fetch_one(&db)
        .await?;
    assert_eq!(tag, "flow");

    Ok(())
}

/// The `*` fork marker only grants through a real `parent_workspace_id` lineage lookup, which the
/// parse-level unit tests cannot reach: they hand `applies_to_workspace` a synthetic chain, so a
/// regression in the lookup or in the `is_fork_scoped()` gate that skips it would pass them.
#[sqlx::test(fixtures("base"))]
#[serial]
async fn test_fork_marker_tag_admission_through_lineage(db: Pool<Postgres>) -> anyhow::Result<()> {
    use windmill_common::worker::{CustomTags, CUSTOM_TAGS_PER_WORKSPACE};

    initialize_tracing().await;

    // For a non-superadmin caller (a superadmin would bypass the scope check entirely).
    async fn allowed(db: &Pool<Postgres>, w_id: &str, tag: &str) -> bool {
        let no_args = std::collections::HashMap::new();
        let args = windmill_queue::PushArgs::from(&no_args);
        windmill_queue::check_tag_available_for_push(db, w_id, tag, &args, false, None)
            .await
            .is_ok()
    }

    // The ancestor chain is cached process-wide by workspace id, so use one no other test takes.
    let fork = "wm-fork-tagmarker";
    sqlx::query!(
        "INSERT INTO workspace (id, name, owner, parent_workspace_id)
         VALUES ($1, $1, 'test-user', 'test-workspace')",
        fork
    )
    .execute(&db)
    .await?;

    CUSTOM_TAGS_PER_WORKSPACE.store(std::sync::Arc::new(CustomTags::from(vec![
        "forky(test-workspace*)".to_string(),
        "bare(test-workspace)".to_string(),
    ])));

    for (w_id, tag) in [("test-workspace", "bare"), ("test-workspace", "forky")] {
        assert!(
            allowed(&db, w_id, tag).await,
            "{tag} should be available in the workspace it names"
        );
    }
    assert!(
        allowed(&db, fork, "forky").await,
        "a `*` tag must be granted to a fork through its parent lineage"
    );
    assert!(
        !allowed(&db, fork, "bare").await,
        "an unmarked tag must not reach a fork of the workspace it names"
    );

    CUSTOM_TAGS_PER_WORKSPACE.store(std::sync::Arc::new(CustomTags::default()));

    Ok(())
}

/// A tag stored with a runnable is refused only where a custom tag restricted to other workspaces
/// covers it: any other tag passes, listed or not, as it does on an instance restricting none.
#[sqlx::test(fixtures("base"))]
#[serial]
async fn test_stored_tag_judged_only_against_workspace_restrictions(
    db: Pool<Postgres>,
) -> anyhow::Result<()> {
    use windmill_common::worker::{CustomTags, CUSTOM_TAGS_PER_WORKSPACE};

    initialize_tracing().await;

    async fn check(
        db: &Pool<Postgres>,
        w_id: &str,
        tag: &str,
        super_admin: bool,
    ) -> Result<(), String> {
        let no_args = std::collections::HashMap::new();
        let args = windmill_queue::PushArgs::from(&no_args);
        windmill_queue::check_tag_reserved_for_push(db, w_id, Some(tag), &args, super_admin)
            .await
            .map_err(|e| e.to_string())
    }

    CUSTOM_TAGS_PER_WORKSPACE.store(std::sync::Arc::new(CustomTags::from(vec![
        "shared".to_string()
    ])));
    assert!(check(&db, "test-workspace", "not-listed", false)
        .await
        .is_ok());

    CUSTOM_TAGS_PER_WORKSPACE.store(std::sync::Arc::new(CustomTags::from(vec![
        "shared".to_string(),
        "gpu(other-workspace)".to_string(),
    ])));
    let refused = check(&db, "test-workspace", "gpu", false)
        .await
        .unwrap_err();
    assert!(
        refused.contains("restricts it to other workspaces"),
        "unexpected refusal: {refused}"
    );
    assert!(check(&db, "other-workspace", "gpu", false).await.is_ok());
    assert!(check(&db, "test-workspace", "gpu", true).await.is_ok());
    for tag in ["shared", "not-listed", "deno"] {
        assert!(
            check(&db, "test-workspace", tag, false).await.is_ok(),
            "{tag} is covered by no workspace restriction"
        );
    }

    CUSTOM_TAGS_PER_WORKSPACE.store(std::sync::Arc::new(CustomTags::default()));

    Ok(())
}

/// A workspace-scoped pattern admits the tags in its range only from the workspaces its scope
/// allows, and a tag listed by its own name with a scope stays inside that scope whatever pattern
/// it fits. The fork lineage and `$workspace` are resolved for a matching pattern.
#[sqlx::test(fixtures("base"))]
#[serial]
async fn test_scoped_custom_tag_pattern_admission(db: Pool<Postgres>) -> anyhow::Result<()> {
    use windmill_common::worker::{CustomTags, CUSTOM_TAGS_PER_WORKSPACE};

    initialize_tracing().await;

    // For a non-superadmin caller (a superadmin would bypass the scope check entirely).
    async fn check(db: &Pool<Postgres>, w_id: &str, tag: &str, size: &str) -> Result<(), String> {
        let args = std::collections::HashMap::from([(
            "size".to_string(),
            serde_json::value::to_raw_value(size).unwrap(),
        )]);
        let args = windmill_queue::PushArgs::from(&args);
        windmill_queue::check_tag_available_for_push(db, w_id, tag, &args, false, None)
            .await
            .map_err(|e| e.to_string())
    }
    async fn allowed(db: &Pool<Postgres>, w_id: &str, tag: &str, size: &str) -> bool {
        check(db, w_id, tag, size).await.is_ok()
    }
    async fn allowed_as_written(db: &Pool<Postgres>, w_id: &str, tag: &str) -> bool {
        windmill_common::jobs::check_tag_available_for_workspace_internal(
            db,
            w_id,
            tag,
            None,
            std::future::ready(w_id.to_string()),
            false,
            None,
        )
        .await
        .is_ok()
    }

    // The ancestor chain is cached process-wide by workspace id, so use one no other test takes.
    let fork = "wm-fork-tagpattern";
    sqlx::query!(
        "INSERT INTO workspace (id, name, owner, parent_workspace_id)
         VALUES ($1, $1, 'test-user', 'test-workspace')",
        fork
    )
    .execute(&db)
    .await?;

    CUSTOM_TAGS_PER_WORKSPACE.store(std::sync::Arc::new(CustomTags::from(vec![
        "gpu-$args[size]".to_string(),
        "$args[size]-secret(test-workspace)".to_string(),
        "gpu-secret(other)".to_string(),
        "$workspace-$args[size](test-workspace*)".to_string(),
        "urgent".to_string(),
        "urgent(other)".to_string(),
    ])));

    let confined = check(&db, "test-workspace", "gpu-$args[size]", "secret").await;
    let checks = [
        (
            "scoped pattern from its workspace",
            allowed(&db, "test-workspace", "cpu-secret", "").await,
        ),
        (
            "scoped pattern refused elsewhere",
            !allowed(&db, "other", "cpu-secret", "").await,
        ),
        (
            "confined tag refused past the patterns it fits",
            confined.is_err(),
        ),
        (
            "global pattern for the tags nothing confines",
            allowed(&db, "test-workspace", "gpu-large", "").await,
        ),
        (
            "confined tag from its workspace",
            allowed(&db, "other", "gpu-secret", "").await,
        ),
        // Listing the tag by name without a scope as well keeps it open everywhere.
        (
            "tag listed both globally and scoped",
            allowed(&db, "test-workspace", "urgent", "").await,
        ),
        // The fork's `$workspace` is its parent's, whose tags its lineage reaches. Written as the
        // resolved tag, not as the entry, so only the pattern can admit it.
        (
            "fork-scoped `$workspace` pattern from a fork",
            allowed(&db, fork, "test-workspace-large", "").await,
        ),
        (
            "fork-scoped `$workspace` pattern refused elsewhere",
            !allowed(&db, "other", "$workspace-$args[size]", "large").await,
        ),
        (
            "as written from its workspace",
            allowed_as_written(&db, "test-workspace", "$args[size]-secret").await,
        ),
        (
            "as written refused elsewhere",
            !allowed_as_written(&db, "other", "$args[size]-secret").await,
        ),
    ];
    CUSTOM_TAGS_PER_WORKSPACE.store(std::sync::Arc::new(CustomTags::default()));

    for (what, ok) in checks {
        assert!(ok, "{what}");
    }
    let confined = confined.unwrap_err();
    assert!(
        confined.contains("the custom tag gpu-secret(other) restricts it to other workspaces")
            && confined.contains("gpu-$args[size]")
            && confined.contains("$args[size]-secret(test-workspace)"),
        "got {confined}"
    );

    Ok(())
}

#[cfg(all(feature = "quickjs", feature = "python"))]
#[sqlx::test(fixtures("base"))]
async fn test_whileloop_propagates_inner_iterator_eval_failure(
    db: Pool<Postgres>,
) -> anyhow::Result<()> {
    initialize_tracing().await;

    // Regression test: while-loop with skip_failures=false whose body has
    // a successful step followed by a for-loop whose iterator expression
    // throws. Previously the iterator-eval failure was silently swallowed
    // because `handle_flow` returning `Err` left the local `success` set to
    // the prior step's outcome (true). The parent while-loop received
    // success=true and kept iterating despite the inner failure.
    let port = 123;
    let flow: FlowValue = serde_json::from_value(serde_json::json!({
        "modules": [
            {
                "id": "outer",
                "value": {
                    "type": "whileloopflow",
                    "skip_failures": false,
                    "modules": [
                        {
                            "id": "prev",
                            "value": {
                                "input_transforms": {
                                    "i": {
                                        "type": "javascript",
                                        "expr": "flow_input.iter.index",
                                    },
                                },
                                "type": "rawscript",
                                "language": "python3",
                                "content": "def main(i): return i",
                            },
                        },
                        {
                            "id": "inner",
                            "value": {
                                "type": "forloopflow",
                                // results.prev is null, so `.does_not_exist` throws.
                                "iterator": {
                                    "type": "javascript",
                                    "expr": "results.prev.does_not_exist",
                                },
                                "skip_failures": false,
                                "parallel": false,
                                "modules": [{
                                    "id": "leaf",
                                    "value": {
                                        "type": "rawscript",
                                        "language": "python3",
                                        "content": "def main(): return 1",
                                    },
                                }],
                            },
                        },
                    ],
                },
                // bound iteration count so without the fix the test fails fast
                // with success=true (rather than running forever); with the fix
                // the loop stops at iter 0 with success=false.
                "stop_after_if": {
                    "expr": "result >= 2",
                    "skip_if_stopped": false,
                },
            },
        ],
    }))
    .unwrap();
    let job = JobPayload::RawFlow { value: flow, path: None, restarted_from: None };

    let cjob = RunJob::from(job).run_until_complete(&db, false, port).await;

    assert!(
        !cjob.success,
        "flow should fail when inner forloop iterator throws inside a while-loop with skip_failures=false"
    );

    Ok(())
}

#[cfg(all(feature = "quickjs", feature = "python"))]
#[sqlx::test(fixtures("base"))]
async fn test_whileloop_skip_if_evaluated_once_at_entry(db: Pool<Postgres>) -> anyhow::Result<()> {
    initialize_tracing().await;

    // Regression test for #11007: `skip_if` on a while-loop module must be
    // evaluated once, at loop entry, using the preceding step's result.
    // Re-evaluating it on every iteration aliases `results.first` to the
    // previous iteration's own result instead, which here lacks `.ok` and
    // makes `skip_if` incorrectly turn true after the first iteration.
    let port = 123;
    let flow: FlowValue = serde_json::from_value(serde_json::json!({
        "modules": [
            {
                "id": "first",
                "value": {
                    "type": "rawscript",
                    "language": "python3",
                    "content": "def main(): return {\"ok\": True}",
                },
            },
            {
                "id": "outer",
                "value": {
                    "type": "whileloopflow",
                    "skip_failures": false,
                    "modules": [
                        {
                            "id": "inner",
                            "value": {
                                "input_transforms": {
                                    "i": {
                                        "type": "javascript",
                                        "expr": "flow_input.iter.index",
                                    },
                                },
                                "type": "rawscript",
                                "language": "python3",
                                "content": "def main(i): return i",
                            },
                        },
                    ],
                },
                "skip_if": { "expr": "!results.first.ok" },
                "stop_after_if": {
                    "expr": "result >= 2",
                    "skip_if_stopped": false,
                },
            },
        ],
    }))
    .unwrap();
    let job = JobPayload::RawFlow { value: flow, path: None, restarted_from: None };

    let cjob = RunJob::from(job).run_until_complete(&db, false, port).await;

    assert!(cjob.success, "flow should succeed");

    let outer_module = get_module(&cjob, "outer").expect("outer module status");
    match outer_module {
        windmill_common::flow_status::FlowStatusModule::Success { skipped, flow_jobs, .. } => {
            assert!(
                !skipped,
                "while-loop must not be skipped: skip_if should only run once, at entry"
            );
            assert_eq!(
                flow_jobs.map(|v| v.len()),
                Some(3),
                "while-loop should run 3 iterations before stop_after_if halts it"
            );
        }
        other => panic!("expected outer module to be Success, got {other:?}"),
    }

    Ok(())
}

#[cfg(all(feature = "quickjs", feature = "python"))]
#[sqlx::test(fixtures("base"))]
async fn test_stop_after_all_iters_if_bad_expr_parallel_branchall(
    db: Pool<Postgres>,
) -> anyhow::Result<()> {
    initialize_tracing().await;

    let port = 123;
    let flow: FlowValue = serde_json::from_value(serde_json::json!({
        "modules": [
            {
                "id": "a",
                "value": {
                    "branches": [
                        {"modules": [{
                            "id": "b",
                            "value": {
                                "input_transforms": { "n": { "type": "javascript", "expr": "flow_input.n" } },
                                "type": "rawscript",
                                "language": "python3",
                                "content": "def main(n): return n",
                            },
                        }]}
                    ],
                    "type": "branchall",
                    "parallel": true,
                },
                "stop_after_all_iters_if": {
                    "expr": "invalid!!!syntax",
                    "skip_if_stopped": false,
                },
            },
        ],
    }))
    .unwrap();
    let job = JobPayload::RawFlow { value: flow, path: None, restarted_from: None };

    let cjob = RunJob::from(job)
        .arg("n", json!(42))
        .run_until_complete(&db, false, port)
        .await;

    assert!(
        !cjob.success,
        "flow should fail when stop_after_all_iters_if has bad expression"
    );

    let result = cjob.json_result().unwrap();
    let error_msg = result["error"]["message"].as_str().unwrap_or("");
    assert!(
        error_msg.contains("stop_after_all_iters_if"),
        "error should mention stop_after_all_iters_if, got: {error_msg}"
    );

    Ok(())
}

#[cfg(all(feature = "quickjs", feature = "python"))]
#[sqlx::test(fixtures("base"))]
async fn test_stop_after_all_iters_if_bad_expr_parallel_forloop(
    db: Pool<Postgres>,
) -> anyhow::Result<()> {
    initialize_tracing().await;

    let port = 123;
    let flow: FlowValue = serde_json::from_value(serde_json::json!({
        "modules": [
            {
                "id": "a",
                "value": {
                    "type": "forloopflow",
                    "iterator": { "type": "javascript", "expr": "result.items" },
                    "skip_failures": false,
                    "parallel": true,
                    "modules": [{
                        "value": {
                            "input_transforms": {
                                "n": { "type": "javascript", "expr": "flow_input.iter.value" },
                            },
                            "type": "rawscript",
                            "language": "python3",
                            "content": "def main(n): return n",
                        },
                    }],
                },
                "stop_after_all_iters_if": {
                    "expr": "invalid!!!syntax",
                    "skip_if_stopped": false,
                },
            },
        ],
    }))
    .unwrap();
    let job = JobPayload::RawFlow { value: flow, path: None, restarted_from: None };

    let cjob = RunJob::from(job)
        .arg("items", json!([1, 2, 3]))
        .run_until_complete(&db, false, port)
        .await;

    assert!(
        !cjob.success,
        "flow should fail when stop_after_all_iters_if has bad expression"
    );

    let result = cjob.json_result().unwrap();
    let error_msg = result["error"]["message"].as_str().unwrap_or("");
    assert!(
        error_msg.contains("stop_after_all_iters_if"),
        "error should mention stop_after_all_iters_if, got: {error_msg}"
    );

    Ok(())
}

// Regression for the savepoint added around `evaluate_stop_after_all_iters_if`.
// The failpoint makes the in-evaluation DB read fail with a transaction-aborting
// error (SELECT 1/0). The caller swallows that error and keeps using the outer
// status-update transaction (later reads + commit). Without the savepoint the
// outer transaction would be aborted and the commit would fail, so the flow job
// would never be marked completed (the worker would error/retry). With the
// savepoint the read failure is isolated, the iteration is marked failed, and
// the flow completes — which is what this test asserts.
#[cfg(all(feature = "failpoints", feature = "quickjs", feature = "python"))]
#[sqlx::test(fixtures("base"))]
async fn test_stop_after_all_iters_if_db_error_isolated_by_savepoint(
    db: Pool<Postgres>,
) -> anyhow::Result<()> {
    initialize_tracing().await;

    let port = 123;
    let flow: FlowValue = serde_json::from_value(serde_json::json!({
        "modules": [
            {
                "id": "a",
                "value": {
                    "type": "forloopflow",
                    "iterator": { "type": "javascript", "expr": "result.items" },
                    "skip_failures": false,
                    "parallel": true,
                    "modules": [{
                        "value": {
                            "input_transforms": {
                                "n": { "type": "javascript", "expr": "flow_input.iter.value" },
                            },
                            "type": "rawscript",
                            "language": "python3",
                            "content": "def main(n): return n",
                        },
                    }],
                },
                "stop_after_all_iters_if": {
                    "expr": "__wm_failpoint_abort_tx__",
                    "skip_if_stopped": false,
                },
            },
        ],
    }))
    .unwrap();
    let job = JobPayload::RawFlow { value: flow, path: None, restarted_from: None };

    // If the savepoint failed to isolate the aborted read, the status-update
    // transaction would be poisoned and the job would never complete, so this
    // call would hang until the worker times out rather than returning.
    let cjob = RunJob::from(job)
        .arg("items", json!([1, 2, 3]))
        .run_until_complete(&db, false, port)
        .await;

    assert!(
        !cjob.success,
        "iteration should be marked failed after the injected read error"
    );
    let result = cjob.json_result().unwrap();
    let error_msg = result["error"]["message"].as_str().unwrap_or("");
    assert!(
        error_msg.contains("stop_after_all_iters_if"),
        "error should mention stop_after_all_iters_if, got: {error_msg}"
    );

    Ok(())
}

#[cfg(all(feature = "quickjs", feature = "python"))]
#[sqlx::test(fixtures("base"))]
async fn test_results_length_in_input_transform(db: Pool<Postgres>) -> anyhow::Result<()> {
    initialize_tracing().await;

    let server = ApiServer::start(db.clone()).await?;
    let port = server.addr.port();

    // Step a returns a list, step b accesses results.a.length via input transform.
    // This tests that the handle_full_regex fast path falls through to QuickJS
    // when the SQL JSON path operator can't resolve JS properties like .length.
    let flow: FlowValue = serde_json::from_value(json!({
        "modules": [
            {
                "id": "a",
                "value": {
                    "type": "rawscript",
                    "language": "python3",
                    "content": "def main(): return [10, 20, 30]",
                },
            },
            {
                "id": "b",
                "value": {
                    "input_transforms": {
                        "v": { "type": "javascript", "expr": "results.a.length" },
                    },
                    "type": "rawscript",
                    "language": "python3",
                    "content": "def main(v): return v",
                },
            },
        ],
    }))
    .unwrap();

    let result =
        RunJob::from(JobPayload::RawFlow { value: flow, path: None, restarted_from: None })
            .run_until_complete(&db, false, port)
            .await
            .json_result()
            .unwrap();

    assert_eq!(
        result,
        json!(3),
        "results.a.length should resolve to 3, not null"
    );

    Ok(())
}

#[cfg(feature = "quickjs")]
#[sqlx::test(fixtures("base"))]
async fn test_whileloop_max_iterations_fails_with_loop_exhausted(
    db: Pool<Postgres>,
) -> anyhow::Result<()> {
    initialize_tracing().await;
    let server = ApiServer::start(db.clone()).await?;

    let flow: FlowValue = serde_json::from_value(serde_json::json!({
        "modules": [{
            "id": "loop",
            "value": {
                "type": "whileloopflow",
                // skip_failures absorbs failed iterations, never the loop's own exhaustion
                "skip_failures": true,
                "max_iterations": 3,
                "modules": [{ "id": "inner", "value": { "type": "identity" } }],
            },
        }],
    }))
    .unwrap();

    let job = RunJob::from(JobPayload::RawFlow { value: flow, path: None, restarted_from: None })
        .run_until_complete(&db, false, server.addr.port())
        .await;

    assert!(!job.success);
    let error = job.json_result().unwrap()["error"].clone();
    assert_eq!(error["name"], "LoopExhausted", "{error}");
    let iterations = job.flow_status.unwrap()["modules"][0]["flow_jobs"]
        .as_array()
        .map(|a| a.len());
    assert_eq!(iterations, Some(3));
    Ok(())
}
