use uuid::Uuid;
use windmill_common::{
    error::{self, Error},
    flows::Step,
    utils::WarnAfterExt,
    DB,
};

pub async fn update_flow_status_in_progress(
    db: &DB,
    _w_id: &str,
    flow: Uuid,
    job_in_progress: Uuid,
) -> error::Result<Step> {
    // Children of a parallel module start concurrently and are tracked in `flow_jobs`, so its
    // `job` would only hold whichever child started last. Writing it rewrites the parent's
    // whole flow_status under its row lock once per child, serializing large parallel loops.
    let r = sqlx::query!(
        "WITH updated AS (
            UPDATE v2_job_status
            SET flow_status = CASE
                WHEN (flow_status->>'step')::integer < 0 THEN
                    jsonb_set(
                        jsonb_set(flow_status, ARRAY['preprocessor_module', 'job'], to_jsonb($1::UUID::TEXT)),
                        ARRAY['preprocessor_module', 'type'],
                        to_jsonb('InProgress'::text)
                    )
                WHEN (flow_status->>'step')::integer < COALESCE(jsonb_array_length(flow_status->'modules'), 0) THEN
                    jsonb_set(
                        jsonb_set(flow_status, ARRAY['modules', (flow_status->>'step')::integer::TEXT, 'job'], to_jsonb($1::UUID::TEXT)),
                        ARRAY['modules', (flow_status->>'step')::integer::TEXT, 'type'],
                        to_jsonb('InProgress'::text)
                    )
                ELSE
                    jsonb_set(
                        jsonb_set(flow_status, ARRAY['failure_module', 'job'], to_jsonb($1::UUID::TEXT)),
                        ARRAY['failure_module', 'type'],
                        to_jsonb('InProgress'::text)
                    )
            END
            WHERE id = $2
              AND (flow_status->>'step')::integer IS NOT NULL
              AND NOT (
                  (flow_status->>'step')::integer >= 0
                  AND (flow_status->>'step')::integer < COALESCE(jsonb_array_length(flow_status->'modules'), 0)
                  AND COALESCE(
                      flow_status->'modules'->((flow_status->>'step')::integer) @> '{\"type\": \"InProgress\", \"parallel\": true}',
                      false
                  )
              )
            RETURNING
                (flow_status->>'step')::integer AS step,
                COALESCE(jsonb_array_length(flow_status->'modules'), 0) AS len
        )
        SELECT step, len FROM updated
        UNION ALL
        SELECT
            (flow_status->>'step')::integer AS step,
            COALESCE(jsonb_array_length(flow_status->'modules'), 0) AS len
        FROM v2_job_status
        WHERE id = $2
          AND NOT EXISTS (SELECT 1 FROM updated)",
        job_in_progress,
        flow
    )
    .fetch_one(db)
    .await
    .map_err(|e| Error::internal_err(format!("fetching step flow status: {e:#}")))?;

    if let Some(step) = r.step {
        Ok(Step::from_i32_and_len(step, r.len.unwrap_or(0) as usize))
    } else {
        Err(Error::internal_err("step is null".to_string()))
    }
}

pub async fn update_workflow_as_code_status(
    db: &DB,
    id: &Uuid,
    parent_job: &Uuid,
) -> error::Result<()> {
    let _ = sqlx::query_scalar!(
        "UPDATE v2_job_status SET
            workflow_as_code_status = jsonb_set(
                jsonb_set(
                    COALESCE(workflow_as_code_status, '{}'::jsonb),
                    array[$1],
                    COALESCE(workflow_as_code_status->$1, '{}'::jsonb)
                ),
                array[$1, 'started_at'],
                to_jsonb(now()::text)
                )
            WHERE id = $2",
        id.to_string(),
        parent_job
    )
    .execute(db)
    .warn_after_seconds(5)
    .await
    .inspect_err(|e| {
        tracing::error!(
            "Could not update parent job `started_at` in workflow as code status: {}",
            e
        )
    });
    Ok(())
}

#[tracing::instrument(level = "trace", skip_all)]
pub async fn get_step_of_flow_status(db: &DB, id: Uuid) -> error::Result<Step> {
    let r = sqlx::query!(
        "SELECT (flow_status->'step')::integer as step, jsonb_array_length(flow_status->'modules') as len
        FROM v2_job_status WHERE id = $1",
        id
    )
    .fetch_one(db)
    .await
    .map_err(|e| Error::internal_err(format!("fetching step flow status: {e:#}")))?;

    if let Some(step) = r.step {
        Ok(Step::from_i32_and_len(step, r.len.unwrap_or(0) as usize))
    } else {
        Err(Error::internal_err("step is null".to_string()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{json, Value};

    async fn seed_flow_status(db: &DB, flow_id: Uuid, flow_status: Value) {
        sqlx::query(
            "INSERT INTO v2_job_queue (id, workspace_id, created_at, scheduled_for, running, tag)
             VALUES ($1, 'starter', now(), now(), true, 'flow')",
        )
        .bind(flow_id)
        .execute(db)
        .await
        .unwrap();
        sqlx::query("INSERT INTO v2_job_status (id, flow_status) VALUES ($1, $2)")
            .bind(flow_id)
            .bind(flow_status)
            .execute(db)
            .await
            .unwrap();
    }

    async fn read_flow_status(db: &DB, flow_id: Uuid) -> Value {
        sqlx::query_scalar("SELECT flow_status FROM v2_job_status WHERE id = $1")
            .bind(flow_id)
            .fetch_one(db)
            .await
            .unwrap()
    }

    #[sqlx::test(migrations = "../migrations")]
    async fn update_flow_status_in_progress_covers_all_step_variants(db: DB) {
        // 1. Regular step
        let flow = Uuid::new_v4();
        let step_job = Uuid::new_v4();
        seed_flow_status(
            &db,
            flow,
            json!({"step": 0, "modules": [{"type": "WaitingForExecutor"}, {"type": "WaitingForPriorSteps"}]}),
        )
        .await;
        let step = update_flow_status_in_progress(&db, "starter", flow, step_job)
            .await
            .unwrap();
        assert!(matches!(step, Step::Step { idx: 0, len: 2 }));
        let status = read_flow_status(&db, flow).await;
        assert_eq!(status["modules"][0]["type"], "InProgress");
        assert_eq!(status["modules"][0]["job"], step_job.to_string());

        // 2. Running parallel module must not be overwritten
        let flow = Uuid::new_v4();
        let existing_job = Uuid::new_v4();
        let child_job = Uuid::new_v4();
        seed_flow_status(
            &db,
            flow,
            json!({"step": 0, "modules": [{"type": "InProgress", "parallel": true, "job": existing_job.to_string()}]}),
        )
        .await;
        let step = update_flow_status_in_progress(&db, "starter", flow, child_job)
            .await
            .unwrap();
        assert!(matches!(step, Step::Step { idx: 0, len: 1 }));
        let status = read_flow_status(&db, flow).await;
        assert_eq!(status["modules"][0]["job"], existing_job.to_string());

        // 3. Preprocessor step (step < 0)
        let flow = Uuid::new_v4();
        let pp_job = Uuid::new_v4();
        seed_flow_status(
            &db,
            flow,
            json!({"step": -1, "modules": [{"type": "WaitingForPriorSteps"}], "preprocessor_module": {"type": "WaitingForExecutor"}}),
        )
        .await;
        let step = update_flow_status_in_progress(&db, "starter", flow, pp_job)
            .await
            .unwrap();
        assert!(matches!(step, Step::PreprocessorStep));
        let status = read_flow_status(&db, flow).await;
        assert_eq!(status["preprocessor_module"]["type"], "InProgress");
        assert_eq!(status["preprocessor_module"]["job"], pp_job.to_string());

        // 4. Failure step (step >= modules.len())
        let flow = Uuid::new_v4();
        let fail_job = Uuid::new_v4();
        seed_flow_status(
            &db,
            flow,
            json!({"step": 1, "modules": [{"type": "Failure"}], "failure_module": {"type": "WaitingForExecutor"}}),
        )
        .await;
        let step = update_flow_status_in_progress(&db, "starter", flow, fail_job)
            .await
            .unwrap();
        assert!(matches!(step, Step::FailureStep));
        let status = read_flow_status(&db, flow).await;
        assert_eq!(status["failure_module"]["type"], "InProgress");
        assert_eq!(status["failure_module"]["job"], fail_job.to_string());

        // 5. Null step returns an error without modifying flow_status
        let flow = Uuid::new_v4();
        seed_flow_status(&db, flow, json!({"step": null, "modules": []})).await;
        let err = update_flow_status_in_progress(&db, "starter", flow, Uuid::new_v4())
            .await
            .unwrap_err();
        assert!(err.to_string().contains("step is null"), "{err}");
        assert_eq!(read_flow_status(&db, flow).await, json!({"step": null, "modules": []}));
    }
}
