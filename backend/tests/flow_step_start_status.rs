//! A flow step that starts marks its module InProgress in the parent's flow_status, chosen from the
//! parent's current step, except a running parallel module, whose children are tracked elsewhere.

use serde_json::{json, Value};
use sqlx::{Pool, Postgres};
use uuid::Uuid;
use windmill_queue::flow_status::update_flow_status_in_progress;

async fn start_step(db: &Pool<Postgres>, flow_status: Value) -> anyhow::Result<(Uuid, Value)> {
    let flow = Uuid::new_v4();
    sqlx::query(
        "INSERT INTO v2_job_queue (id, workspace_id, scheduled_for, running, tag) \
         VALUES ($1, 'test-workspace', now(), true, 'flow')",
    )
    .bind(flow)
    .execute(db)
    .await?;
    sqlx::query("INSERT INTO v2_job_status (id, flow_status) VALUES ($1, $2)")
        .bind(flow)
        .bind(flow_status)
        .execute(db)
        .await?;

    let step_job = Uuid::new_v4();
    update_flow_status_in_progress(db, flow, step_job).await?;

    let status = sqlx::query_scalar("SELECT flow_status FROM v2_job_status WHERE id = $1")
        .bind(flow)
        .fetch_one(db)
        .await?;
    Ok((step_job, status))
}

#[sqlx::test(fixtures("base"))]
async fn a_starting_step_marks_the_module_of_the_current_step(
    db: Pool<Postgres>,
) -> anyhow::Result<()> {
    let waiting = json!({"type": "WaitingForExecutor"});
    let in_progress = |job: Uuid| json!({"type": "InProgress", "job": job.to_string()});

    let (job, s) = start_step(
        &db,
        json!({"step": 1, "modules": [{"type": "Success"}, waiting]}),
    )
    .await?;
    assert_eq!(s["modules"][1], in_progress(job));
    assert_eq!(s["modules"][0], json!({"type": "Success"}));

    let (job, s) = start_step(
        &db,
        json!({"step": -1, "modules": [waiting], "preprocessor_module": waiting}),
    )
    .await?;
    assert_eq!(s["preprocessor_module"], in_progress(job));
    assert_eq!(s["modules"][0], waiting);

    let (job, s) = start_step(
        &db,
        json!({"step": 1, "modules": [{"type": "Failure"}], "failure_module": waiting}),
    )
    .await?;
    assert_eq!(s["failure_module"], in_progress(job));

    let running =
        json!({"type": "InProgress", "parallel": true, "job": Uuid::new_v4().to_string()});
    let (_, s) = start_step(&db, json!({"step": 0, "modules": [running]})).await?;
    assert_eq!(
        s["modules"][0], running,
        "a running parallel module is left as it is"
    );
    Ok(())
}
