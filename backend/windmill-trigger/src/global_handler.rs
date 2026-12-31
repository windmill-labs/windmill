use crate::trigger_helpers::trigger_runnable_inner;
use axum::{
    extract::{Extension, Path},
    response::Json,
};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::value::RawValue;
use sqlx::PgConnection;
use std::collections::HashMap;
use uuid::Uuid;
use windmill_api_auth::ApiAuthed;
use windmill_api_jobs::execution::cancel_jobs;
use windmill_common::{
    db::{UserDB, DB},
    error::{self, Error, Result},
    feature_usage::log_feature_usage,
    jobs::{delete_jobs, ChosenBy, JobTriggerKind},
    triggers::TriggerMetadata,
};

#[derive(sqlx::FromRow)]
pub struct SuspendedTrigger {
    pub script_path: String,
    pub is_flow: bool,
    pub edited_by: String,
    pub permissioned_as: String,
    pub edited_at: DateTime<Utc>,
    pub error_handler_path: Option<String>,
    pub error_handler_args: Option<sqlx::types::Json<HashMap<String, serde_json::Value>>>,
    pub retry: Option<sqlx::types::Json<windmill_common::flows::Retry>>,
}

async fn get_suspended_trigger(
    tx: &mut PgConnection,
    workspace_id: &str,
    trigger_kind: &JobTriggerKind,
    path: &str,
) -> Result<SuspendedTrigger> {
    // Only trigger kinds backed by a `<kind>_trigger` table support reassignment.
    // `app`/`ui`/`job` (and webhook/schedule) have no such table, so reject them with a clear
    // error instead of failing on a missing-relation database error below.
    match trigger_kind {
        JobTriggerKind::Webhook
        | JobTriggerKind::Schedule
        | JobTriggerKind::App
        | JobTriggerKind::Ui
        | JobTriggerKind::Job => {
            return Err(Error::BadRequest(format!(
                "{} triggers do not support job reassignment",
                trigger_kind
            )));
        }
        _ => {}
    }

    let table_name = format!("{}_trigger", trigger_kind.to_string());

    let fields = vec![
        "script_path",
        "is_flow",
        "edited_by",
        "permissioned_as",
        "edited_at",
        "error_handler_path",
        "error_handler_args",
        "retry",
    ];

    let sql = format!(
        r#"SELECT
        {}
    FROM
        {}
    WHERE
        workspace_id = $1 AND
        path = $2
    "#,
        fields.join(", "),
        table_name
    );

    sqlx::query_as(&sql)
        .bind(workspace_id)
        .bind(path)
        .fetch_optional(&mut *tx)
        .await?
        .ok_or_else(|| Error::NotFound(format!("Trigger not found at path: {}", path)))
}

struct JobWithArgs {
    id: Uuid,
    args: Option<sqlx::types::Json<HashMap<String, Box<RawValue>>>>,
    created_at: chrono::DateTime<chrono::Utc>,
    kind: windmill_common::jobs::JobKind,
}

#[derive(Deserialize, Serialize, Default)]
pub struct ReassignJobsBody {
    #[serde(default)]
    pub job_ids: Option<Vec<Uuid>>,
}

pub async fn resume_suspended_trigger_jobs(
    authed: ApiAuthed,
    Extension(db): Extension<DB>,
    Extension(user_db): Extension<UserDB>,
    Path((w_id, trigger_kind, trigger_path)): Path<(String, JobTriggerKind, String)>,
    Json(body): Json<ReassignJobsBody>,
) -> error::Result<Json<String>> {
    let mut tx = user_db.clone().begin(&authed).await?;

    let trigger = get_suspended_trigger(&mut *tx, &w_id, &trigger_kind, &trigger_path).await?;

    let jobs = if let Some(job_ids) = body.job_ids.as_ref() {
        if job_ids.is_empty() {
            vec![]
        } else {
            sqlx::query_as!(
                JobWithArgs,
                r#"
                    SELECT
                        id,
                        args as "args: _",
                        created_at,
                        kind AS "kind: _"
                    FROM v2_job
                    WHERE workspace_id = $1
                      AND (
                            kind = 'unassigned_script'::JOB_KIND OR
                            kind = 'unassigned_flow'::JOB_KIND OR
                            kind = 'unassigned_singlestepflow'::JOB_KIND
                      )
                      AND trigger_kind = $2
                      AND trigger = $3
                      AND id = ANY($4)
                "#,
                w_id,
                trigger_kind as _,
                trigger_path,
                job_ids as _,
            )
            .fetch_all(&mut *tx)
            .await?
        }
    } else {
        sqlx::query_as!(
            JobWithArgs,
            r#"
                SELECT
                    id,
                    args as "args: _",
                    created_at,
                    kind AS "kind: _"
                FROM v2_job
                WHERE workspace_id = $1
                  AND (
                        kind = 'unassigned_script'::JOB_KIND OR
                        kind = 'unassigned_flow'::JOB_KIND OR
                        kind = 'unassigned_singlestepflow'::JOB_KIND
                  )
                  AND trigger_kind = $2
                  AND trigger = $3
            "#,
            w_id,
            trigger_kind as _,
            trigger_path,
        )
        .fetch_all(&mut *tx)
        .await?
    };

    let trigger_metadata = TriggerMetadata::new(Some(trigger_path.clone()), trigger_kind.clone());

    let l = jobs.len();
    let mut unsuspended_in_place = 0;
    // A re-pushed job runs as the trigger does, as it would have had it not been parked, not as
    // whoever resumes it.
    let mut trigger_authed: Option<ApiAuthed> = None;

    for job in jobs {
        // If job was created after trigger was edited, simply update it to unsuspend
        // instead of deleting and repushing
        if job.created_at > trigger.edited_at {
            unsuspended_in_place += 1;
            // Map the placeholder unassigned kind back to its assigned counterpart so
            // singlestepflow wrappers (retry/error_handler/skip_handler) keep their
            // flow-orchestrator identity.
            let job_kind = match job.kind {
                windmill_common::jobs::JobKind::UnassignedSinglestepFlow => {
                    windmill_common::jobs::JobKind::SingleStepFlow
                }
                windmill_common::jobs::JobKind::UnassignedFlow => {
                    windmill_common::jobs::JobKind::Flow
                }
                windmill_common::jobs::JobKind::UnassignedScript => {
                    windmill_common::jobs::JobKind::Script
                }
                _ if trigger.is_flow => windmill_common::jobs::JobKind::Flow,
                _ => windmill_common::jobs::JobKind::Script,
            };

            sqlx::query!(
                "UPDATE v2_job SET kind = $1 WHERE id = $2",
                job_kind as _,
                job.id
            )
            .execute(&mut *tx)
            .await?;

            // Update the job to unsuspend it and set the correct kind
            sqlx::query!(
                "UPDATE v2_job_queue SET scheduled_for = now() WHERE id = $1",
                job.id
            )
            .execute(&mut *tx)
            .await?;
        } else {
            // Job was created before trigger edit - delete and repush with new configuration
            // Pass the transaction to trigger_runnable_inner so everything is in the same transaction
            let run_as = match &trigger_authed {
                Some(a) => a.clone(),
                None => {
                    let email = windmill_common::users::get_email_from_permissioned_as(
                        &trigger.permissioned_as,
                        &w_id,
                        &db,
                    )
                    .await?;
                    let a = windmill_api_auth::fetch_api_authed_from_permissioned_as(
                        trigger.permissioned_as.clone(),
                        email,
                        &w_id,
                        &db,
                        Some(format!("{}-{}", trigger_kind, trigger_path)),
                    )
                    .await?;
                    trigger_authed = Some(a.clone());
                    a
                }
            };
            let (_uuid, _delete_after_use, _early_return, _has_failure_module, tx_o) =
                trigger_runnable_inner(
                    &db,
                    Some(tx),
                    Some(user_db.clone()),
                    run_as,
                    ChosenBy::Deployed,
                    &w_id,
                    &windmill_common::runnable_ref::RunnableRef::from_path(
                        &trigger.script_path,
                        trigger.is_flow,
                    )?,
                    windmill_queue::PushArgsOwned {
                        extra: None,
                        args: job.args.map(|a| a.0).unwrap_or_default(),
                    },
                    trigger.retry.as_ref(),
                    trigger.error_handler_path.as_deref(),
                    trigger.error_handler_args.as_ref(),
                    trigger_path.clone(),
                    None,
                    trigger_metadata.clone(),
                    None,
                )
                .await?;

            tx = match tx_o {
                Some(tx) => tx,
                None => {
                    return Err(error::Error::internal_err(
                        "Transaction should be returned when passed in".to_string(),
                    ));
                }
            };

            // Delete the unassigned job from all related tables
            sqlx::query!("DELETE FROM v2_job_queue WHERE id = $1", job.id)
                .execute(&mut *tx)
                .await?;

            sqlx::query!("DELETE FROM v2_job_runtime WHERE id = $1", job.id)
                .execute(&mut *tx)
                .await?;

            sqlx::query!("DELETE FROM job_perms WHERE job_id = $1", job.id)
                .execute(&mut *tx)
                .await?;

            sqlx::query!("DELETE FROM concurrency_key WHERE job_id = $1", job.id)
                .execute(&mut *tx)
                .await?;

            sqlx::query!("DELETE FROM debounce_key WHERE job_id = $1", job.id)
                .execute(&mut *tx)
                .await?;

            sqlx::query!("DELETE FROM debounce_stale_data WHERE job_id = $1", job.id)
                .execute(&mut *tx)
                .await?;

            delete_jobs(&mut *tx, &[job.id]).await?;
        }
    }

    tx.commit().await?;

    // A repushed job is counted as `fired` inside `push`, before this commit, so
    // a resume that rolls back still counts it; accepted for a telemetry counter.
    // One unsuspended in place never goes through `push`, so it is counted here.
    for _ in 0..unsuspended_in_place {
        log_feature_usage("trigger", "fired", trigger_kind.as_str());
    }
    for _ in 0..l {
        log_feature_usage("trigger", "resumed", trigger_kind.as_str());
    }

    Ok(Json(format!("Reassigned {} jobs", l)))
}

pub async fn cancel_suspended_trigger_jobs(
    authed: ApiAuthed,
    Extension(db): Extension<DB>,
    Extension(user_db): Extension<UserDB>,
    Path((w_id, trigger_kind, trigger_path)): Path<(String, JobTriggerKind, String)>,
    Json(body): Json<ReassignJobsBody>,
) -> error::Result<Json<String>> {
    let mut tx = user_db.clone().begin(&authed).await?;

    // Get the list of job IDs to cancel
    let jobs_to_cancel = if let Some(job_ids) = body.job_ids.as_ref() {
        if job_ids.is_empty() {
            vec![]
        } else {
            sqlx::query_scalar!(
                "SELECT id FROM v2_job
                 WHERE workspace_id = $1
                   AND (kind = 'unassigned_script'::JOB_KIND OR kind = 'unassigned_flow'::JOB_KIND OR kind = 'unassigned_singlestepflow'::JOB_KIND)
                   AND trigger_kind = $2
                   AND trigger = $3
                   AND id = ANY($4)",
                w_id,
                trigger_kind as _,
                trigger_path,
                job_ids as _,
            )
            .fetch_all(&mut *tx)
            .await?
        }
    } else {
        sqlx::query_scalar!(
            "SELECT id FROM v2_job
             WHERE workspace_id = $1
               AND (kind = 'unassigned_script'::JOB_KIND OR kind = 'unassigned_flow'::JOB_KIND OR kind = 'unassigned_singlestepflow'::JOB_KIND)
               AND trigger_kind = $2
               AND trigger = $3",
            w_id,
            trigger_kind as _,
            trigger_path,
        )
        .fetch_all(&mut *tx)
        .await?
    };

    tx.commit().await?;

    let count = jobs_to_cancel.len();

    if count > 0 {
        let cancelled_jobs = cancel_jobs(
            jobs_to_cancel,
            &db,
            &authed,
            w_id.as_str(),
            true,
        )
        .await?;
        for _ in 0..cancelled_jobs.0.len() {
            log_feature_usage("trigger", "discarded", trigger_kind.as_str());
        }
        Ok(Json(format!("Canceled {} jobs", cancelled_jobs.0.len())))
    } else {
        Ok(Json(format!("No jobs to cancel")))
    }
}
