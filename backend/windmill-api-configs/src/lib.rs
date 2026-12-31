/*
 * Author: Ruben Fiszel
 * Copyright: Windmill Labs, Inc 2022
 * This file and its contents are licensed under the AGPLv3 License.
 * Please see the included NOTICE for copyright information and
 * LICENSE-AGPL for a copy of the license.
 */

use axum::{
    extract::{Extension, Path, Query},
    routing::{get, post},
    Json, Router,
};

use serde::{Deserialize, Serialize};
use sqlx::FromRow;
use windmill_audit::audit_oss::audit_log;
use windmill_audit::ActionKind;
use windmill_common::{
    error::{self},
    utils::Pagination,
    worker::MIN_PERIODIC_SCRIPT_INTERVAL_SECONDS,
    DB,
};

use windmill_api_auth::{is_instance_admin, require_devops_role, ApiAuthed};

pub fn global_service() -> Router {
    Router::new()
        .route("/list_worker_groups", get(list_worker_groups))
        .route("/update/{name}", post(update_config).delete(delete_config))
        .route("/get/{name}", get(get_config))
        .route("/list", get(list_configs))
        .route(
            "/list_autoscaling_events/{worker_group}",
            get(list_autoscaling_events),
        )
        .route(
            "/autoscaling_diagnostics/{worker_group}",
            get(get_autoscaling_diagnostics),
        )
        .route(
            "/autoscaling_recording/{worker_group}",
            post(set_autoscaling_recording),
        )
        .route("/test_autoscaling/{worker_group}", post(test_autoscaling))
        .route(
            "/native_kubernetes_autoscaling_healthcheck",
            get(native_kubernetes_autoscaling_healthcheck),
        )
        .route(
            "/list_available_python_versions",
            get(list_available_python_versions),
        )
        .route(
            "/list_all_workspace_dependencies",
            get(list_all_workspace_dependencies),
        )
        .route(
            "/list_all_dedicated_with_deps",
            get(list_all_dedicated_with_deps),
        )
}

#[derive(Serialize, Deserialize, FromRow)]
struct Config {
    name: Option<String>,
    config: serde_json::Value,
}

/// Credential-bearing fields across the `ObjectSettings` variants, which are flattened into a
/// single object by the `type` tag.
const OBJECT_STORE_SECRET_KEYS: &[&str] =
    &["access_key", "secret_key", "accessKey", "serviceAccountKey"];

/// What an obfuscated read shows a caller who may not see the real credential.
const OBJECT_STORE_SECRET_MASK: &str = "*****";

/// Blank the secrets in one worker-group config, in place.
///
/// Worker-group configs are instance-global and expose `env_vars_static` and the bucket
/// credentials of `object_store_cache_config`; a job token (capped at workspace admin) gets this
/// view even when its identity is a superadmin, as does a devops user who is not an instance
/// admin. See `is_instance_admin` (GHSA-hfh4-cx4h-3fcr). Every route that returns a worker-group
/// config must go through here — a single unobfuscated read hands over the whole bucket.
fn obfuscate_worker_config(config: &mut serde_json::Value) {
    let Some(config) = config.as_object_mut() else {
        return;
    };
    if let Some(env_vars) = config
        .get_mut("env_vars_static")
        .and_then(|v| v.as_object_mut())
    {
        for (_, value) in env_vars.iter_mut() {
            // the value is a string, so to_string() it and take -2 to drop the quotes
            *value = serde_json::json!("*".repeat(value.to_string().len().saturating_sub(2)));
        }
    }
    if let Some(store) = config
        .get_mut("object_store_cache_config")
        .and_then(|v| v.as_object_mut())
    {
        for key in OBJECT_STORE_SECRET_KEYS {
            if let Some(secret) = store.get_mut(*key) {
                *secret = serde_json::json!(OBJECT_STORE_SECRET_MASK);
            }
        }
    }
}

/// Put back the credentials behind [`OBJECT_STORE_SECRET_MASK`]. A devops user who is not an
/// instance admin edits the group from the obfuscated view, so a plain save would otherwise
/// store the mask as the secret and take the group's dependency cache offline — silently, since
/// a worker that cannot build its override just falls back to caching on local disk.
async fn restore_masked_object_store_secrets(
    db: &DB,
    name: &str,
    config: &mut serde_json::Value,
) -> error::Result<()> {
    if !has_masked_object_store_secret(config) {
        return Ok(());
    }
    let stored = sqlx::query_as!(
        Config,
        "SELECT name, config FROM config WHERE name = $1",
        name
    )
    .fetch_optional(db)
    .await?
    .map(|c| c.config);
    restore_object_store_secrets(config, stored.as_ref());
    Ok(())
}

fn has_masked_object_store_secret(config: &serde_json::Value) -> bool {
    let Some(store) = config.get("object_store_cache_config") else {
        return false;
    };
    OBJECT_STORE_SECRET_KEYS
        .iter()
        .any(|k| store.get(k).and_then(|v| v.as_str()) == Some(OBJECT_STORE_SECRET_MASK))
}

/// The half of [`restore_masked_object_store_secrets`] after the read.
fn restore_object_store_secrets(
    config: &mut serde_json::Value,
    stored: Option<&serde_json::Value>,
) {
    let stored = stored
        .and_then(|c| c.get("object_store_cache_config"))
        .and_then(|v| v.as_object())
        .cloned();
    let Some(store) = config
        .get_mut("object_store_cache_config")
        .and_then(|v| v.as_object_mut())
    else {
        return;
    };
    for key in OBJECT_STORE_SECRET_KEYS {
        if store.get(*key).and_then(|v| v.as_str()) != Some(OBJECT_STORE_SECRET_MASK) {
            continue;
        }
        match stored.as_ref().and_then(|s| s.get(*key)) {
            Some(secret) => store.insert(key.to_string(), secret.clone()),
            // Nothing to put back: drop the mask rather than store it.
            None => store.remove(*key),
        };
    }
}

async fn list_worker_groups(
    authed: ApiAuthed,
    Extension(db): Extension<DB>,
) -> error::JsonResult<Vec<Config>> {
    let mut configs_raw = sqlx::query_as!(
        Config,
        "SELECT name, config FROM config WHERE name LIKE 'worker__%'"
    )
    .fetch_all(&db)
    .await?;
    // Remove the 'worker__' prefix from all config names
    for config in configs_raw.iter_mut() {
        if let Some(name) = &config.name {
            if name.starts_with("worker__") {
                config.name = Some(name.strip_prefix("worker__").unwrap().to_string());
            }
        }
    }
    if !is_instance_admin(&db, &authed).await? {
        for config in configs_raw.iter_mut() {
            obfuscate_worker_config(&mut config.config);
        }
    }
    Ok(Json(configs_raw))
}

async fn get_config(
    authed: ApiAuthed,
    Path(name): Path<String>,
    Extension(db): Extension<DB>,
) -> error::JsonResult<Option<serde_json::Value>> {
    require_devops_role(&db, &authed).await?;

    let mut config = sqlx::query_as!(
        Config,
        "SELECT name, config FROM config WHERE name = $1",
        name
    )
    .fetch_optional(&db)
    .await?
    .map(|c| c.config);

    if !is_instance_admin(&db, &authed).await? {
        if let Some(config) = config.as_mut() {
            obfuscate_worker_config(config);
        }
    }

    Ok(Json(config))
}

async fn update_config(
    Path(name): Path<String>,
    Extension(db): Extension<DB>,
    authed: ApiAuthed,
    Json(mut config): Json<serde_json::Value>,
) -> error::Result<String> {
    require_devops_role(&db, &authed).await?;

    if name.starts_with("worker__") {
        restore_masked_object_store_secrets(&db, &name, &mut config).await?;
    }

    #[cfg(not(feature = "enterprise"))]
    let config = if name.starts_with("worker__") {
        // In CE, only allow setting worker_tags, cache_clear, init_bash, native_mode, paused and
        // disable_job_proxy
        serde_json::json!({
            "worker_tags": config.get("worker_tags"),
            "cache_clear": config.get("cache_clear"),
            "init_bash": config.get("init_bash"),
            "native_mode": config.get("native_mode"),
            "paused": config.get("paused"),
            "disable_job_proxy": config.get("disable_job_proxy")
        })
    } else {
        config
    };

    if name.starts_with("worker__") {
        let periodic_script_bash = config
            .get("periodic_script_bash")
            .filter(|v| !v.is_null())
            .and_then(|v| v.as_str())
            .filter(|s| !s.is_empty());

        let periodic_script_interval = config
            .get("periodic_script_interval_seconds")
            .filter(|v| !v.is_null());

        match (periodic_script_bash, periodic_script_interval) {
            (Some(_), Some(interval_value)) => {
                if let Some(interval) = interval_value.as_u64() {
                    if interval < MIN_PERIODIC_SCRIPT_INTERVAL_SECONDS {
                        return Err(error::Error::BadRequest(format!(
                            "Periodic script interval must be at least {} seconds, got {} seconds",
                            MIN_PERIODIC_SCRIPT_INTERVAL_SECONDS, interval
                        )));
                    }
                } else {
                    return Err(error::Error::BadRequest(
                        "Periodic script interval must be a valid number".to_string(),
                    ));
                }
            }
            (Some(_), None) => {
                return Err(error::Error::BadRequest(
                    "Periodic script interval must be specified when periodic script is configured"
                        .to_string(),
                ));
            }
            _ => {}
        }
    }

    let mut tx = db.begin().await?;
    let previous = if name.starts_with("worker__") {
        sqlx::query_scalar!(
            "SELECT config FROM config WHERE name = $1 FOR UPDATE",
            &name
        )
        .fetch_optional(&mut *tx)
        .await?
        .flatten()
    } else {
        None
    };
    let is_set = |c: Option<&serde_json::Value>, k: &str| {
        c.and_then(|c| c.get(k)).and_then(|v| v.as_bool()) == Some(true)
    };
    let was_paused = is_set(previous.as_ref(), "paused");
    let was_serving_dev = is_set(previous.as_ref(), "serves_dev_workspaces");
    let was_reserve = is_set(previous.as_ref(), "fairness_reserve");
    sqlx::query!(
        "INSERT INTO config (name, config) VALUES ($1, $2) ON CONFLICT (name) DO UPDATE SET config = EXCLUDED.config",
        &name,
        config
    )
    .execute(&mut *tx)
    .await?;

    audit_log(
        &mut *tx,
        &authed,
        "worker_config.update",
        ActionKind::Update,
        "global",
        Some(&name),
        None,
    )
    .await?;
    tx.commit().await?;

    if name.starts_with("worker__") {
        let paused = is_set(Some(&config), "paused");
        if paused != was_paused {
            windmill_common::feature_usage::log_feature_usage(
                "worker_group",
                "pause_toggle",
                if paused { "pause" } else { "resume" },
            );
        }
        let serving_dev = is_set(Some(&config), "serves_dev_workspaces");
        if serving_dev != was_serving_dev {
            windmill_common::feature_usage::log_feature_usage(
                "worker_group",
                "dev_workspaces_toggle",
                if serving_dev { "serve" } else { "stop" },
            );
        }
        let reserve = is_set(Some(&config), "fairness_reserve");
        if reserve != was_reserve {
            windmill_common::feature_usage::log_feature_usage(
                "worker_group",
                "fairness_reserve_toggle",
                if reserve { "enable" } else { "disable" },
            );
        }
    }
    Ok(format!("Updated config {name}"))
}

async fn delete_config(
    Path(name): Path<String>,
    Extension(db): Extension<DB>,
    authed: ApiAuthed,
) -> error::Result<String> {
    require_devops_role(&db, &authed).await?;

    let mut tx = db.begin().await?;

    let deleted = sqlx::query!("DELETE FROM config WHERE name = $1 RETURNING name", name)
        .fetch_all(&mut *tx)
        .await?;

    audit_log(
        &mut *tx,
        &authed,
        "worker_config.delete",
        ActionKind::Delete,
        "global",
        Some(&name),
        None,
    )
    .await?;
    tx.commit().await?;
    if deleted.len() == 0 {
        return Err(error::Error::NotFound(format!(
            "Config {name} not found",
            name = name
        )));
    }
    Ok(format!("Deleted config {name}"))
}

#[derive(Serialize, Deserialize, FromRow)]
struct AutoscalingEvent {
    id: i64,
    worker_group: String,
    event_type: Option<String>,
    desired_workers: i32,
    reason: Option<String>,
    applied_at: chrono::DateTime<chrono::Utc>,
}

async fn list_autoscaling_events(
    Extension(db): Extension<DB>,
    Path(worker_group): Path<String>,
    Query(mut pagination): Query<Pagination>,
) -> error::JsonResult<Vec<AutoscalingEvent>> {
    if pagination.per_page.is_none() {
        pagination.per_page = Some(5);
    }
    let (per_page, offset) = windmill_common::utils::paginate(pagination);

    // applied_at is a naive TIMESTAMP; reinterpret it as UTC so the response
    // includes a timezone (otherwise the browser parses it as local time and
    // TimeAgo clamps future timestamps to "0s ago").
    let events = sqlx::query_as!(
        AutoscalingEvent,
        r#"SELECT id, worker_group, event_type::text, desired_workers, reason, (applied_at AT TIME ZONE 'UTC') AS "applied_at!: chrono::DateTime<chrono::Utc>" FROM autoscaling_event WHERE worker_group = $1 ORDER BY applied_at DESC LIMIT $2 OFFSET $3"#,
        worker_group,
        per_page as i64,
        offset as i64
    )
    .fetch_all(&db)
    .await?;
    Ok(Json(events))
}

/// How long a recording of a worker group's autoscaling decisions lasts once started. It ends
/// by itself so it cannot be left on.
const AUTOSCALING_RECORDING_SECS: i64 = 24 * 60 * 60;

/// The most recent decisions returned. A tick runs every 15-20s and decisions are kept 48h,
/// which is at most 11,520 of them.
const MAX_AUTOSCALING_DECISIONS: i64 = 12_000;

#[derive(Serialize)]
struct AutoscalingDecision {
    recorded_at: chrono::DateTime<chrono::Utc>,
    worker_count: i32,
    occupancy_rate_15s: Option<f32>,
    occupancy_rate_5m: Option<f32>,
    occupancy_rate_30m: Option<f32>,
    jobs_waiting: serde_json::Value,
    decision: String,
}

#[derive(Serialize)]
struct AutoscalingDiagnostics {
    recording_until: Option<chrono::DateTime<chrono::Utc>>,
    recording_started_by: Option<String>,
    decision_count: i64,
    decisions: Vec<AutoscalingDecision>,
}

#[derive(Deserialize)]
struct AutoscalingDiagnosticsQuery {
    include_decisions: Option<bool>,
}

async fn get_autoscaling_diagnostics(
    authed: ApiAuthed,
    Extension(db): Extension<DB>,
    Path(worker_group): Path<String>,
    Query(query): Query<AutoscalingDiagnosticsQuery>,
) -> error::JsonResult<AutoscalingDiagnostics> {
    require_devops_role(&db, &authed).await?;
    let recording = sqlx::query!(
        "SELECT until, started_by FROM autoscaling_recording WHERE worker_group = $1 AND until > now()",
        worker_group
    )
    .fetch_optional(&db)
    .await?;
    let decision_count = sqlx::query_scalar!(
        "SELECT count(*) AS \"count!\" FROM autoscaling_decision WHERE worker_group = $1",
        worker_group
    )
    .fetch_one(&db)
    .await?;
    if query.include_decisions == Some(false) {
        return Ok(Json(AutoscalingDiagnostics {
            recording_until: recording.as_ref().map(|r| r.until),
            recording_started_by: recording.map(|r| r.started_by),
            decision_count,
            decisions: vec![],
        }));
    }
    let mut decisions = sqlx::query_as!(
        AutoscalingDecision,
        "SELECT recorded_at, worker_count, occupancy_rate_15s, occupancy_rate_5m, occupancy_rate_30m, jobs_waiting, decision
         FROM autoscaling_decision WHERE worker_group = $1 ORDER BY recorded_at DESC LIMIT $2",
        worker_group,
        MAX_AUTOSCALING_DECISIONS
    )
    .fetch_all(&db)
    .await?;
    decisions.reverse();
    Ok(Json(AutoscalingDiagnostics {
        recording_until: recording.as_ref().map(|r| r.until),
        recording_started_by: recording.map(|r| r.started_by),
        decision_count,
        decisions,
    }))
}

#[derive(Deserialize)]
struct SetAutoscalingRecording {
    record: bool,
}

async fn set_autoscaling_recording(
    authed: ApiAuthed,
    Extension(db): Extension<DB>,
    Path(worker_group): Path<String>,
    Json(body): Json<SetAutoscalingRecording>,
) -> error::Result<String> {
    require_devops_role(&db, &authed).await?;
    let mut tx = db.begin().await?;
    if body.record {
        sqlx::query!(
            "INSERT INTO autoscaling_recording (worker_group, until, started_by)
             VALUES ($1, now() + make_interval(secs => $2), $3)
             ON CONFLICT (worker_group) DO UPDATE SET until = EXCLUDED.until, started_by = EXCLUDED.started_by",
            worker_group,
            AUTOSCALING_RECORDING_SECS as f64,
            authed.email
        )
        .execute(&mut *tx)
        .await?;
    } else {
        sqlx::query!(
            "DELETE FROM autoscaling_recording WHERE worker_group = $1",
            worker_group
        )
        .execute(&mut *tx)
        .await?;
    }
    audit_log(
        &mut *tx,
        &authed,
        if body.record {
            "worker_config.autoscaling_recording_start"
        } else {
            "worker_config.autoscaling_recording_stop"
        },
        ActionKind::Update,
        "global",
        Some(&worker_group),
        None,
    )
    .await?;
    tx.commit().await?;
    Ok(if body.record {
        format!("Recording the autoscaling decisions of {worker_group} for 24h")
    } else {
        format!("Stopped recording the autoscaling decisions of {worker_group}")
    })
}

#[cfg(all(feature = "enterprise", feature = "private"))]
#[derive(Deserialize)]
struct KubernetesHealthcheckQuery {
    worker_group: Option<String>,
    #[serde(flatten)]
    target: windmill_autoscaling::autoscaling_ee::KubernetesTarget,
}

#[cfg(all(feature = "enterprise", feature = "private"))]
async fn native_kubernetes_autoscaling_healthcheck(
    authed: ApiAuthed,
    Extension(db): Extension<DB>,
    Query(query): Query<KubernetesHealthcheckQuery>,
) -> Result<(), windmill_autoscaling::kubernetes_integration_ee::KubeError> {
    require_devops_role(&db, &authed).await.map_err(|e| {
        windmill_autoscaling::kubernetes_integration_ee::KubeError::Other(e.to_string())
    })?;

    windmill_autoscaling::kubernetes_integration_ee::kubernetes_healthcheck(
        query.worker_group.as_deref(),
        &query.target,
    )
    .await
}

#[cfg(not(all(feature = "enterprise", feature = "private")))]
async fn native_kubernetes_autoscaling_healthcheck() -> Result<(), error::Error> {
    Err(error::Error::BadRequest(
        "Native Kubernetes autoscaling available only in the enterprise version".to_string(),
    ))
}

#[derive(Serialize)]
struct TestAutoscalingResponse {
    job_id: Option<String>,
}

#[cfg(all(feature = "enterprise", feature = "private"))]
async fn test_autoscaling(
    authed: ApiAuthed,
    Extension(db): Extension<DB>,
    Path(worker_group): Path<String>,
    Json(test): Json<windmill_autoscaling::autoscaling_ee::TestAutoscaling>,
) -> error::JsonResult<TestAutoscalingResponse> {
    require_devops_role(&db, &authed).await?;
    audit_log(
        &db,
        &authed,
        "worker_config.test_autoscaling",
        ActionKind::Execute,
        "global",
        Some(&worker_group),
        None,
    )
    .await?;
    let job_id = windmill_autoscaling::autoscaling_ee::test_autoscaling(
        &db,
        &worker_group,
        test,
        &authed.email,
    )
    .await?;
    Ok(Json(TestAutoscalingResponse {
        job_id: job_id.map(|id| id.to_string()),
    }))
}

#[cfg(not(all(feature = "enterprise", feature = "private")))]
async fn test_autoscaling() -> error::JsonResult<TestAutoscalingResponse> {
    Err(error::Error::BadRequest(
        "Autoscaling available only in the enterprise version".to_string(),
    ))
}

async fn list_available_python_versions() -> error::JsonResult<Vec<String>> {
    #[cfg(not(all(feature = "python", feature = "run_inline")))]
    return Err(error::Error::BadRequest(
        "Python listing available only with 'python' feature enabled".to_string(),
    ));

    #[cfg(all(feature = "python", feature = "run_inline"))]
    use itertools::Itertools;
    #[cfg(all(feature = "python", feature = "run_inline"))]
    return Ok(Json(
        windmill_worker::PyV::list_available_python_versions()
            .await
            .iter()
            .map(|v| v.to_string())
            .collect_vec(),
    ));
}

#[cfg(feature = "enterprise")]
async fn list_configs(
    authed: ApiAuthed,
    Extension(db): Extension<DB>,
) -> error::JsonResult<Vec<Config>> {
    require_devops_role(&db, &authed).await?;
    let mut configs = sqlx::query_as!(Config, "SELECT name, config FROM config")
        .fetch_all(&db)
        .await?;
    if !is_instance_admin(&db, &authed).await? {
        for config in configs.iter_mut() {
            obfuscate_worker_config(&mut config.config);
        }
    }
    Ok(Json(configs))
}

#[cfg(not(feature = "enterprise"))]
async fn list_configs() -> error::JsonResult<String> {
    Err(error::Error::BadRequest(
        "Config listing available only in the enterprise version".to_string(),
    ))
}

#[derive(Serialize)]
struct WorkspaceDependencySummary {
    workspace_id: String,
    name: Option<String>,
    language: windmill_common::scripts::ScriptLang,
}

async fn list_all_workspace_dependencies(
    authed: ApiAuthed,
    Extension(db): Extension<DB>,
) -> error::JsonResult<Vec<WorkspaceDependencySummary>> {
    require_devops_role(&db, &authed).await?;
    let deps = sqlx::query!(
        r#"SELECT workspace_id, name, language AS "language: windmill_common::scripts::ScriptLang"
           FROM workspace_dependencies
           WHERE archived = false
           ORDER BY workspace_id, name"#,
    )
    .fetch_all(&db)
    .await?;
    Ok(Json(
        deps.into_iter()
            .map(|r| WorkspaceDependencySummary {
                workspace_id: r.workspace_id,
                name: r.name,
                language: r.language,
            })
            .collect(),
    ))
}

#[derive(Serialize)]
struct DedicatedScriptDepsWithWorkspace {
    workspace_id: String,
    path: String,
    language: windmill_common::scripts::ScriptLang,
    workspace_dep_names: Vec<String>,
}

async fn list_all_dedicated_with_deps(
    authed: ApiAuthed,
    Extension(db): Extension<DB>,
) -> error::JsonResult<Vec<DedicatedScriptDepsWithWorkspace>> {
    require_devops_role(&db, &authed).await?;

    let rows = sqlx::query!(
        r#"SELECT DISTINCT ON (workspace_id, path)
                  workspace_id, path, language AS "language: windmill_common::scripts::ScriptLang", content
           FROM script
           WHERE archived = false
             AND dedicated_worker = true
             AND language = ANY($1::text[]::SCRIPT_LANG[])
           ORDER BY workspace_id, path, created_at DESC"#,
        &["python3", "bun", "bunnative", "deno"] as &[&str],
    )
    .fetch_all(&db)
    .await?;

    let result = rows
        .into_iter()
        .map(|row| {
            let dep_names =
                windmill_common::scripts::extract_workspace_dependencies_annotated_refs(
                    &row.language,
                    &row.content,
                    &row.path,
                )
                .map(|refs| refs.external)
                .unwrap_or_default();
            DedicatedScriptDepsWithWorkspace {
                workspace_id: row.workspace_id,
                path: row.path,
                language: row.language,
                workspace_dep_names: dep_names,
            }
        })
        .collect();

    Ok(Json(result))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The mask an obfuscated read hands out must never be storable as the credential itself:
    /// a devops user who is not an instance admin edits the group from that view, and a worker
    /// that cannot build its override degrades to a local-only cache without failing a job, so
    /// the breakage would go unnoticed.
    #[test]
    fn masked_secrets_survive_a_save_from_the_obfuscated_view() {
        let stored = serde_json::json!({
            "object_store_cache_config": {
                "type": "S3", "bucket": "cache", "access_key": "AKIA", "secret_key": "s3cr3t"
            },
            "env_vars_static": { "TOKEN": "hunter2" },
        });

        let mut shown = stored.clone();
        obfuscate_worker_config(&mut shown);
        let store = &shown["object_store_cache_config"];
        assert_eq!(store["secret_key"], OBJECT_STORE_SECRET_MASK);
        assert_eq!(store["access_key"], OBJECT_STORE_SECRET_MASK);
        assert_eq!(store["bucket"], "cache");
        assert_ne!(shown["env_vars_static"]["TOKEN"], "hunter2");

        let mut saved = shown.clone();
        saved["object_store_cache_config"]["bucket"] = serde_json::json!("other");
        restore_object_store_secrets(&mut saved, Some(&stored));
        let store = &saved["object_store_cache_config"];
        assert_eq!(store["secret_key"], "s3cr3t");
        assert_eq!(store["access_key"], "AKIA");
        assert_eq!(store["bucket"], "other");
    }

    #[test]
    fn a_mask_with_nothing_behind_it_is_dropped_rather_than_stored() {
        let mut saved = serde_json::json!({
            "object_store_cache_config": { "type": "S3", "secret_key": OBJECT_STORE_SECRET_MASK }
        });
        restore_object_store_secrets(&mut saved, None);
        assert!(saved["object_store_cache_config"]
            .get("secret_key")
            .is_none());
    }
}
