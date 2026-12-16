use windmill_common::DB;

use axum::{
    extract::Path,
    routing::{get, post},
    Extension, Json, Router,
};
use serde::{Deserialize, Serialize};
use tower_http::cors::{Any, CorsLayer};
use uuid::Uuid;
use windmill_common::{
    error::{self, Error},
    job_metrics::{
        record_metric, register_metric_for_job, JobStatsRecord, MetricKind, MetricNumericValue,
    },
};

pub fn workspaced_service() -> Router {
    let cors = CorsLayer::new()
        .allow_methods([http::Method::GET, http::Method::POST])
        .allow_headers([http::header::CONTENT_TYPE, http::header::AUTHORIZATION])
        .allow_origin(Any);

    Router::new()
        .route("/get/{id}", post(get_job_metrics).layer(cors.clone()))
        .route(
            "/set_progress/{id}",
            post(set_job_progress).layer(cors.clone()),
        )
        .route(
            "/get_progress/{id}",
            get(get_job_progress).layer(cors.clone()),
        )
}

#[derive(Deserialize)]
struct JobStatsRequest {
    from_timestamp: Option<chrono::DateTime<chrono::Utc>>,
    to_timestamp: Option<chrono::DateTime<chrono::Utc>>,
    timeseries_max_datapoints: Option<u32>, // default to 100, any value lower than that will be ignored. Set to 0 to retrieve all
}

#[derive(Serialize)]
struct JobStatsResponse {
    metrics_metadata: Vec<MetricsMetadata>,
    scalar_metrics: Vec<ScalarMetric>,
    timeseries_metrics: Vec<TimeseriesMetric>,
}

#[derive(Serialize)]
pub struct MetricsMetadata {
    pub id: String,
    pub name: Option<String>,
}

#[derive(Serialize)]
struct ScalarMetric {
    metric_id: String,
    value: f64,
}

#[derive(Serialize)]
struct TimeseriesMetric {
    metric_id: String,
    values: Vec<DataPoint>,
}

#[derive(Debug, Clone, Serialize)]
pub struct DataPoint {
    pub timestamp: chrono::DateTime<chrono::Utc>,
    pub value: f64,
}

async fn get_job_metrics(
    Extension(db): Extension<DB>,
    Path((w_id, job_id)): Path<(String, Uuid)>,
    Json(JobStatsRequest { from_timestamp, to_timestamp, timeseries_max_datapoints }): Json<
        JobStatsRequest,
    >,
) -> error::JsonResult<JobStatsResponse> {
    let records = sqlx::query_as::<_, JobStatsRecord>(
        "SELECT workspace_id, job_id, metric_id, metric_name, metric_kind, scalar_int, scalar_float, timestamps, timeseries_int, timeseries_float, timeseries_start, offsets_cs FROM job_stats WHERE workspace_id = $1 AND job_id = $2",
    )
    .bind(w_id)
    .bind(job_id)
    .fetch_all(&db)
    .await?;

    let mut metrics_metadata: Vec<MetricsMetadata> = vec![];
    let mut scalar_metrics: Vec<ScalarMetric> = vec![];
    let mut timeseries_metrics: Vec<TimeseriesMetric> = vec![];

    for record in records {
        let metric_id = record.metric_id.clone();
        match record.metric_kind {
            MetricKind::ScalarInt => {
                let value = record.scalar_int.unwrap_or_default() as f64;
                scalar_metrics.push(ScalarMetric { metric_id: metric_id.clone(), value });
            }
            MetricKind::ScalarFloat => {
                let value = record.scalar_float.unwrap_or_default() as f64;
                scalar_metrics.push(ScalarMetric { metric_id: metric_id.clone(), value });
            }
            MetricKind::TimeseriesInt => {
                let timestamps = resolve_timestamps(&record);
                let timeseries_int = record.timeseries_int.unwrap_or_default();
                if timestamps.len() != timeseries_int.len() {
                    tracing::warn!("Timeseries metric {} has an invalid shape. timestamps: {}, measurements: {}", metric_id, timestamps.len(), timeseries_int.len());
                }
                let (timestamps, timeseries_int) = timeseries_sample(
                    from_timestamp,
                    to_timestamp,
                    timeseries_max_datapoints,
                    timestamps,
                    timeseries_int,
                );
                let values: Vec<DataPoint> = timestamps
                    .iter()
                    .zip(timeseries_int.iter())
                    .map(|(ts, v)| DataPoint { timestamp: *ts, value: *v as f64 })
                    .collect();
                timeseries_metrics.push(TimeseriesMetric { metric_id: metric_id.clone(), values });
            }
            MetricKind::TimeseriesFloat => {
                let timestamps = resolve_timestamps(&record);
                let timeseries_float = record.timeseries_float.unwrap_or_default();
                if timestamps.len() != timeseries_float.len() {
                    tracing::warn!("Timeseries metric {} has an invalid shape. timestamps: {}, measurements: {}", metric_id, timestamps.len(), timeseries_float.len());
                }
                let (timestamps, timeseries_float) = timeseries_sample(
                    from_timestamp,
                    to_timestamp,
                    timeseries_max_datapoints,
                    timestamps,
                    timeseries_float,
                );
                let values: Vec<DataPoint> = timestamps
                    .iter()
                    .zip(timeseries_float.iter())
                    .map(|(ts, v)| DataPoint { timestamp: *ts, value: *v as f64 })
                    .collect();
                timeseries_metrics.push(TimeseriesMetric { metric_id: metric_id.clone(), values });
            }
        };
        metrics_metadata.push(MetricsMetadata { id: metric_id, name: record.metric_name });
    }

    let response = JobStatsResponse { metrics_metadata, scalar_metrics, timeseries_metrics };
    Ok(Json(response))
}

/// Reconstruct full timestamps from `timeseries_start` + `offsets_cs` if available,
/// otherwise fall back to legacy `timestamps` column.
fn resolve_timestamps(record: &JobStatsRecord) -> Vec<chrono::DateTime<chrono::Utc>> {
    if let (Some(start), Some(offsets)) = (record.timeseries_start, &record.offsets_cs) {
        if !offsets.is_empty() {
            return offsets
                .iter()
                .map(|&cs| start + chrono::Duration::milliseconds(cs as i64 * 10))
                .collect();
        }
    }
    // Legacy fallback: use the full timestamps column
    record.timestamps.clone().unwrap_or_default()
}
#[derive(Deserialize)]
struct JobProgressSetRequest {
    percent: i32,
    /// Optional parent flow id
    /// Used to modify flow status
    /// Specifically `progress` field in corresponding FlowStatusModule in `InProgress` state
    flow_job_id: Option<Uuid>,
}

async fn set_job_progress(
    authed: windmill_api_auth::ApiAuthed,
    Extension(db): Extension<DB>,
    Extension(user_db): Extension<windmill_common::db::UserDB>,
    Path((w_id, job_id)): Path<(String, Uuid)>,
    Json(JobProgressSetRequest { percent, flow_job_id }): Json<JobProgressSetRequest>,
) -> error::JsonResult<()> {
    // A job reports its own progress. Anyone else must see the job, narrowed by the
    // token's tag filter: through the caller's row policies on v2_job, or as the user who
    // launched it (an app component that runs as its owner is hidden from the launcher's
    // row policies).
    if authed.job_id != Some(job_id) {
        let tags = windmill_api_auth::get_scope_tags(&authed)
            .map(|tags| tags.into_iter().map(str::to_string).collect::<Vec<_>>());
        let mut tx = user_db.begin(&authed).await?;
        let visible = sqlx::query_scalar!(
            "SELECT EXISTS(SELECT 1 FROM v2_job WHERE id = $1 AND workspace_id = $2
                AND ($3::text[] IS NULL OR tag = ANY($3)))",
            job_id,
            w_id,
            tags.as_deref()
        )
        .fetch_one(&mut *tx)
        .await?
        .unwrap_or(false);
        tx.commit().await?;
        let visible = visible
            || sqlx::query_scalar!(
                "SELECT EXISTS(SELECT 1 FROM v2_job WHERE id = $1 AND workspace_id = $2
                    AND created_by = $3 AND ($4::text[] IS NULL OR tag = ANY($4)))",
                job_id,
                w_id,
                authed.username,
                tags.as_deref()
            )
            .fetch_one(&db)
            .await?
            .unwrap_or(false);
        if !visible {
            return Err(Error::NotFound(format!("Job {job_id} not found")));
        }
    }
    // The progress goes into the flow the job runs in, and no other.
    if let Some(flow_job_id) = flow_job_id {
        let own_flow = sqlx::query_scalar!(
            "SELECT $2 IN (parent_job, root_job, flow_innermost_root_job) FROM v2_job
            WHERE id = $1 AND workspace_id = $3",
            job_id,
            flow_job_id,
            &w_id
        )
        .fetch_optional(&db)
        .await?
        .flatten()
        .unwrap_or(false);
        if !own_flow {
            return Err(error::Error::PermissionDenied(format!(
                "flow job {flow_job_id} is not the flow of job {job_id}"
            )));
        }
    }
    // If flow_job_id exists, than we should modify flow_status of corresponding module
    // Individual jobs and flows are handled differently
    if let Some(flow_job_id) = flow_job_id {
        // `v2_job_status` has no workspace_id column and the root db handle
        // bypasses RLS (the per-row policy on the table is also inert today —
        // `ENABLE ROW LEVEL SECURITY` was never set). Scope the update by
        // joining `v2_job` so the URL's workspace_id confines tampering to the
        // caller's workspace; without this, an authed member of any workspace
        // could overwrite the flow `progress` UI field of a flow in another
        // workspace given just the flow UUID.
        // TODO: Return error if trying to set completed job?
        sqlx::query!(
            "UPDATE v2_job_status s
                SET flow_status = JSONB_SET(s.flow_status, ARRAY['modules', s.flow_status->>'step', 'progress'], $1)
                FROM v2_job j
                WHERE s.id = $2 AND j.id = s.id AND j.workspace_id = $3",
            serde_json::json!(percent.clamp(0, 99)),
            flow_job_id,
            w_id,
        )
        .execute(&db)
        .await?;
    }

    let record_progress = || {
        record_metric(
            &db,
            w_id.clone(),
            job_id,
            "progress_perc".to_owned(),
            MetricNumericValue::Integer(percent),
        )
    };

    // Try to record
    if let Err(err) = record_progress().await {
        if matches!(err, Error::MetricNotFound(..)) {
            // Register
            // TODO: Reset progress after job is finished (in case it reruns same job)?
            _ = register_metric_for_job(
                &db,
                w_id.clone(),
                job_id,
                "progress_perc".to_string(),
                MetricKind::ScalarInt,
                Some("Job Execution Progress (%)".to_owned()),
            )
            .await?;
            // Retry recording progress
            record_progress().await.map_err(|err| {
                // If for some reason it still returns same error, this error will be converted to BadRequest and returned
                if let Error::MetricNotFound(body) = err {
                    Error::BadRequest(body)
                } else {
                    err
                }
            })?;
        } else {
            return Err(err);
        }
    };
    return Ok(Json(()));
}

async fn get_job_progress(
    Extension(db): Extension<DB>,
    Path((w_id, job_id)): Path<(String, Uuid)>,
) -> error::JsonResult<Option<i32>> {
    let progress: Option<Option<i32>> = sqlx::query_scalar!(
            "SELECT (scalar_int)::int FROM job_stats WHERE job_id = $1 AND workspace_id = $2 AND metric_id = 'progress_perc'",
            job_id, w_id)
            .fetch_optional(&db)
            .await?;

    let respond_value = if let Some(Some(progress)) = progress {
        Some(progress.clamp(0, 99))
    } else {
        None
    };

    Ok(Json(respond_value))
}

fn timeseries_sample<T: Copy>(
    from: Option<chrono::DateTime<chrono::Utc>>,
    to: Option<chrono::DateTime<chrono::Utc>>,
    _datapoints: Option<u32>,
    timestamps: Vec<chrono::DateTime<chrono::Utc>>,
    values: Vec<T>,
) -> (Vec<chrono::DateTime<chrono::Utc>>, Vec<T>) {
    if timestamps.len() != values.len() {
        tracing::warn!("Timeseries metric has an invalid shape. It doesn't have one timestamp per measurement. (timestamps: {:?}, measurements: {:?})", timestamps.len(), values.len());
        return (vec![], vec![]);
    }
    let mut filtered_timestamp: Vec<chrono::DateTime<chrono::Utc>> = vec![];
    let mut filtered_values: Vec<T> = vec![];
    for (idx, timestamp) in timestamps.iter().enumerate() {
        if *timestamp > from.unwrap_or(chrono::DateTime::<chrono::Utc>::MIN_UTC)
            && *timestamp < to.unwrap_or(chrono::DateTime::<chrono::Utc>::MAX_UTC)
        {
            filtered_timestamp.push(timestamps[idx]);
            filtered_values.push(values[idx]);
        }
    }
    // TODO: implement sampling
    return (filtered_timestamp, filtered_values);
}
