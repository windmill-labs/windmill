/*
 * Author: Ruben Fiszel
 * Copyright: Windmill Labs, Inc 2022
 * This file and its contents are licensed under the AGPLv3 License.
 * Please see the included NOTICE for copyright information and
 * LICENSE-AGPL for a copy of the license.
 */

use std::{collections::HashMap, sync::Arc};

use serde_json::value::RawValue;
use sqlx::types::Json;
use uuid::Uuid;

use windmill_common::client::AuthedClient;
use windmill_common::worker::Connection;
use windmill_queue::CanceledBy;

use crate::common::{OccupancyMetrics, StreamNotifier};

#[cfg(feature = "deno_core")]
use crate::handle_child::run_future_with_polling_update_job_poller;

// Re-export IdContext from windmill-jseval for backward compatibility
pub use windmill_jseval::IdContext;

/// What `expr` reads as `error` in the steps of a `catch`: the caught error rather than the
/// previous step's.
fn caught_error(
    expr: &str,
    flow_input: Option<&HashMap<String, Box<RawValue>>>,
) -> Option<Arc<Box<RawValue>>> {
    flow_input
        .filter(|_| expr.contains("error"))?
        .get(windmill_common::jobs::CAUGHT_ERROR_ARG)
        .map(|error| Arc::new(error.clone()))
}

pub async fn eval_timeout(
    expr: String,
    mut transform_context: HashMap<String, Arc<Box<RawValue>>>,
    flow_input: Option<mappable_rc::Marc<HashMap<String, Box<RawValue>>>>,
    flow_env: Option<&HashMap<String, Box<RawValue>>>,
    authed_client: Option<&AuthedClient>,
    by_id: Option<&IdContext>,
    ctx: Option<Vec<(String, String)>>,
) -> anyhow::Result<Box<RawValue>> {
    let expr = expr.trim().to_string();

    if let Some(error) = caught_error(&expr, flow_input.as_deref()) {
        transform_context.insert("error".to_string(), error);
    }

    tracing::debug!(
        "evaluating js eval: {} with context {:?}",
        expr,
        transform_context
    );

    if let Some(value) = transform_context.get(&expr) {
        return Ok(value.as_ref().to_owned());
    }

    if let Some(value) =
        windmill_jseval::try_exact_property_access(&expr, flow_input.as_ref(), flow_env)
    {
        return Ok(value);
    }

    let p_ids = by_id.map(|x| {
        [
            format!("results.{}", x.previous_id),
            format!("results?.{}", x.previous_id),
            format!("results[\"{}\"]", x.previous_id),
            format!("results?.[\"{}\"]", x.previous_id),
        ]
    });

    if p_ids.is_some()
        && transform_context.contains_key("previous_result")
        && p_ids.as_ref().unwrap().iter().any(|x| x == &expr)
    {
        return Ok(transform_context
            .get("previous_result")
            .unwrap()
            .as_ref()
            .clone());
    }

    if let (Some(by_id), Some(authed_client)) = (by_id, authed_client) {
        if let Some(result) = windmill_jseval::handle_full_regex(&expr, authed_client, by_id).await
        {
            return result;
        }
    }

    let mut attempts = 0;
    loop {
        let result = windmill_jseval::eval_timeout_quickjs(
            expr.clone(),
            transform_context.clone(),
            flow_input.clone(),
            flow_env,
            authed_client,
            by_id,
            ctx.clone(),
        )
        .await;

        match result {
            Ok(v) => return Ok(v),
            // A transient stop (no helper free, or reading results took the time) is tried
            // again; an expression stopped at its own limit fails its step at once.
            Err(e)
                if attempts < 2
                    && !windmill_jseval::is_time_limit(&e)
                    && e.to_string().contains("took too long") =>
            {
                attempts += 1;
                tracing::warn!(
                    "js eval timed out (attempt {}/3), retrying in 5s: {}",
                    attempts,
                    expr
                );
                tokio::time::sleep(std::time::Duration::from_secs(5)).await;
            }
            Err(e) => return Err(e),
        }
    }
}

/// [`eval_timeout`] for an expression that only reads `flow_input`, `flow_env`, `results` and,
/// in a `catch`, `error`, bounded by `timeout` in total: no retry, and QuickJS is interrupted
/// at the limit.
pub async fn eval_within(
    timeout: std::time::Duration,
    expr: &str,
    flow_input: mappable_rc::Marc<HashMap<String, Box<RawValue>>>,
    flow_env: Option<&HashMap<String, Box<RawValue>>>,
    authed_client: &AuthedClient,
    by_id: &IdContext,
) -> anyhow::Result<Box<RawValue>> {
    let expr = expr.trim();
    if let Some(value) =
        windmill_jseval::try_exact_property_access(expr, Some(&flow_input), flow_env)
    {
        return Ok(value);
    }
    let context = caught_error(expr, Some(&flow_input))
        .map(|error| HashMap::from([("error".to_string(), error)]))
        .unwrap_or_default();
    let eval = async {
        if let Some(result) = windmill_jseval::handle_full_regex(expr, authed_client, by_id).await {
            return result;
        }
        windmill_jseval::eval_timeout_quickjs_within(
            timeout,
            expr.to_string(),
            context,
            Some(flow_input),
            flow_env,
            Some(authed_client),
            Some(by_id),
            None,
        )
        .await
    };
    tokio::time::timeout(timeout, eval)
        .await
        .map_err(|_| anyhow::anyhow!("`{expr}` took longer than {}ms", timeout.as_millis()))?
}

/// Adds `step_id`, `job_id` and `flow_path` to a native script's thrown error, as the
/// subprocess wrappers do from the same env vars.
pub fn with_step_context(
    e: windmill_common::error::Error,
    reserved_variables: &HashMap<String, String>,
) -> windmill_common::error::Error {
    use windmill_common::error::Error;
    let Error::ExecutionRawError(raw) = &e else {
        return e;
    };
    let var = |k: &str| reserved_variables.get(k).map(String::as_str);
    match add_step_context(
        raw,
        var("WM_FLOW_STEP_ID"),
        var("WM_JOB_ID"),
        var("WM_FLOW_PATH"),
    ) {
        Some(raw) => Error::ExecutionRawError(raw),
        None => e,
    }
}

/// Returns `err` with the non-empty context fields set, or `None` if it is not a JSON object.
pub fn add_step_context(
    err: &RawValue,
    step_id: Option<&str>,
    job_id: Option<&str>,
    flow_path: Option<&str>,
) -> Option<Box<RawValue>> {
    let Ok(serde_json::Value::Object(mut err)) = serde_json::from_str(err.get()) else {
        return None;
    };
    for (key, v) in [
        ("step_id", step_id),
        ("job_id", job_id),
        ("flow_path", flow_path),
    ] {
        if let Some(v) = v.filter(|v| !v.is_empty()) {
            err.insert(key.to_string(), serde_json::Value::String(v.to_string()));
        }
    }
    Some(windmill_common::worker::to_raw_value(&err))
}

#[cfg(feature = "deno_core")]
pub async fn transpile_ts(workspace_id: &str, code: &str) -> anyhow::Result<String> {
    windmill_runtime_nativets::transpile_ts_for(workspace_id, code).await
}

#[cfg(not(feature = "deno_core"))]
pub async fn transpile_ts(_workspace_id: &str, _code: &str) -> anyhow::Result<String> {
    Ok("require deno".to_string())
}

#[cfg(not(feature = "deno_core"))]
pub async fn eval_fetch_timeout(
    _env_code: String,
    _ts_expr: String,
    _js_expr: String,
    _args: Option<&Json<HashMap<String, Box<RawValue>>>>,
    _script_entrypoint_override: Option<String>,
    _job_id: Uuid,
    _job_timeout: Option<i32>,
    _conn: &Connection,
    _mem_peak: &mut i32,
    _canceled_by: &mut Option<CanceledBy>,
    _worker_name: &str,
    _w_id: &str,
    _load_client: bool,
    _occupation_metrics: &mut OccupancyMetrics,
    _stream_notifier: Option<StreamNotifier>,
    _has_stream: &mut bool,
) -> anyhow::Result<Box<RawValue>> {
    use serde_json::value::to_raw_value;
    Ok(to_raw_value("require deno_core").unwrap())
}

#[cfg(feature = "deno_core")]
pub async fn eval_fetch_timeout(
    env_code: String,
    ts_expr: String,
    js_expr: String,
    args: Option<&Json<HashMap<String, Box<RawValue>>>>,
    script_entrypoint_override: Option<String>,
    job_id: Uuid,
    job_timeout: Option<i32>,
    conn: &Connection,
    mem_peak: &mut i32,
    canceled_by: &mut Option<CanceledBy>,
    worker_name: &str,
    w_id: &str,
    load_client: bool,
    occupation_metrics: &mut OccupancyMetrics,
    stream_notifier: Option<StreamNotifier>,
    has_stream: &mut bool,
) -> windmill_common::error::Result<Box<RawValue>> {
    let otel_initialized = {
        #[cfg(all(feature = "private", feature = "enterprise"))]
        {
            crate::DENO_OTEL_INITIALIZED.load(std::sync::atomic::Ordering::SeqCst)
        }
        #[cfg(not(all(feature = "private", feature = "enterprise")))]
        {
            false
        }
    };

    let stream_notifier_update: Option<Arc<dyn Fn() + Send + Sync + 'static>> = stream_notifier
        .map(|sn| {
            Arc::new(move || {
                sn.update_flow_status_with_stream_job();
            }) as Arc<dyn Fn() + Send + Sync + 'static>
        });

    let result_f = windmill_runtime_nativets::eval_fetch_timeout(
        env_code,
        ts_expr,
        js_expr,
        args,
        script_entrypoint_override,
        job_id,
        conn,
        w_id,
        load_client,
        otel_initialized,
        stream_notifier_update,
    );

    let (res, new_has_stream) = run_future_with_polling_update_job_poller(
        job_id,
        job_timeout,
        conn,
        mem_peak,
        canceled_by,
        result_f,
        worker_name,
        w_id,
        &mut Some(occupation_metrics),
        Box::pin(futures::stream::once(async { 0 })),
    )
    .await?;
    *has_stream = new_has_stream;
    *mem_peak = (res.get().len() / 1000) as i32;
    Ok(res)
}
