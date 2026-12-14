// A flow restarted from a step that succeeds resolves the failed run it was made from.
//
// Uses the *runtime* sqlx API, so it needs no `.sqlx` offline cache entry.
use sqlx::{Pool, Postgres};
use uuid::Uuid;

use windmill_common::jobs::JobKind;
use windmill_common::users::username_to_permissioned_as;
use windmill_queue::jobs::{resolve_restarted_flows_if_succeeded, MiniCompletedJob};

const WS: &str = "test-workspace";
const FLOW: &str = "f/system/flow";

fn restart(id: Uuid, kind: JobKind) -> MiniCompletedJob {
    MiniCompletedJob {
        id,
        workspace_id: WS.to_string(),
        runnable_id: None,
        scheduled_for: chrono::Utc::now(),
        parent_job: None,
        flow_innermost_root_job: None,
        runnable_path: Some(FLOW.to_string()),
        kind,
        started_at: Some(chrono::Utc::now()),
        permissioned_as: username_to_permissioned_as("test-user"),
        created_by: "test-user".to_string(),
        script_lang: None,
        permissioned_as_email: "test@windmill.dev".to_string(),
        flow_step_id: None,
        trigger_kind: None,
        trigger: None,
        priority: None,
        concurrent_limit: None,
        tag: "flow".to_string(),
        cache_ttl: None,
        cache_ignore_s3_path: None,
        runnable_settings_handle: None,
        build_binary_only: false,
        job_token_scopes: None,
    }
}

async fn seed(db: &Pool<Postgres>, id: Uuid, kind: &str, status: &str, from: Option<Uuid>) {
    sqlx::query(
        "INSERT INTO v2_job (id, workspace_id, kind, runnable_path)
         VALUES ($1, $2, $3::job_kind, $4)",
    )
    .bind(id)
    .bind(WS)
    .bind(kind)
    .bind(FLOW)
    .execute(db)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO v2_job_completed (id, workspace_id, duration_ms, status, flow_status)
         VALUES ($1, $2, 1, $3::job_status,
            jsonb_build_object('restarted_from', jsonb_build_object('flow_job_id', $4::uuid)))",
    )
    .bind(id)
    .bind(WS)
    .bind(status)
    .bind(from)
    .execute(db)
    .await
    .unwrap();
}

async fn resolutions(db: &Pool<Postgres>) -> Vec<(Uuid, Option<String>)> {
    sqlx::query_as("SELECT job_id, note FROM job_resolution ORDER BY resolved_at")
        .fetch_all(db)
        .await
        .unwrap()
}

// The walk goes back through failed restarts, keeps a human's note, and stops at a run that
// did not fail.
#[sqlx::test(migrations = "../migrations", fixtures("base"))]
async fn succeeding_restart_resolves_the_flows_it_restarted(db: Pool<Postgres>) {
    let [canceled, a, b, c] = [(); 4].map(|_| Uuid::new_v4());
    seed(&db, canceled, "flow", "canceled", None).await;
    seed(&db, a, "flow", "failure", Some(canceled)).await;
    seed(&db, b, "flow", "failure", Some(a)).await;
    seed(&db, c, "flow", "success", Some(b)).await;
    sqlx::query(
        "INSERT INTO job_resolution (job_id, workspace_id, note) VALUES ($1, $2, 'explained')",
    )
    .bind(b)
    .bind(WS)
    .execute(&db)
    .await
    .unwrap();

    resolve_restarted_flows_if_succeeded(&db, &restart(c, JobKind::Flow))
        .await
        .unwrap();

    assert_eq!(
        resolutions(&db).await,
        vec![
            (b, Some("explained".to_string())),
            (a, Some(format!("Restarted as {c}"))),
        ],
    );
}

// A flow preview runs the definition its request carried, so it is no evidence that a
// deployed run's failure was handled.
#[sqlx::test(migrations = "../migrations", fixtures("base"))]
async fn preview_restart_does_not_resolve_a_deployed_run(db: Pool<Postgres>) {
    let [deployed, preview] = [(); 2].map(|_| Uuid::new_v4());
    seed(&db, deployed, "flow", "failure", None).await;
    seed(&db, preview, "flowpreview", "success", Some(deployed)).await;

    resolve_restarted_flows_if_succeeded(&db, &restart(preview, JobKind::FlowPreview))
        .await
        .unwrap();

    assert_eq!(resolutions(&db).await, vec![]);
}
