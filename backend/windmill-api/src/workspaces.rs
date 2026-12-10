/*
 * Author: Ruben Fiszel
 * Copyright: Windmill Labs, Inc 2022
 * This file and its contents are licensed under the AGPLv3 License.
 * Please see the included NOTICE for copyright information and
 * LICENSE-AGPL for a copy of the license.
 */

// Re-export everything from windmill-api-workspaces
pub use windmill_api_workspaces::workspaces::*;
use windmill_api_workspaces::workspaces::{build_copilot_settings_state, InstanceAISummary};

use crate::ai::{
    attach_custom_ai_reasoning_levels, invalidate_ai_request_cache_for_workspace, AIConfig,
};
use crate::db::ApiAuthed;
#[cfg(feature = "oauth2")]
use crate::oauth2_oss::workspace_connect_slack;
use crate::teams_oss::{
    connect_teams, edit_teams_command, run_teams_message_test_job,
    workspaces_list_available_teams_channels, workspaces_list_available_teams_ids,
};
use axum::{
    extract::{Extension, Path},
    routing::{get, post},
    Json, Router,
};
use windmill_audit::audit_oss::audit_log;
use windmill_audit::ActionKind;
use windmill_common::{
    error::{Error, JsonResult},
    utils::require_admin,
    DB,
};
use windmill_git_sync::{handle_deployment_metadata, DeployedObject};

#[cfg(feature = "enterprise")]
use axum::extract::Query;
#[cfg(feature = "enterprise")]
use serde::Deserialize;
use serde::Serialize;
#[cfg(feature = "enterprise")]
use windmill_common::error::Result;
#[cfg(feature = "enterprise")]
use windmill_common::utils::require_admin_or_devops;

/// Wraps the subcrate's workspaced_service with routes that depend on windmill-api internals.
pub fn workspaced_service() -> Router {
    let router = windmill_api_workspaces::workspaces::workspaced_service()
        .route("/edit_teams_command", post(edit_teams_command))
        .route(
            "/available_teams_ids",
            get(workspaces_list_available_teams_ids),
        )
        .route(
            "/available_teams_channels",
            get(workspaces_list_available_teams_channels),
        )
        .route("/connect_teams", post(connect_teams))
        .route(
            "/run_teams_message_test_job",
            post(run_teams_message_test_job),
        )
        .route("/tarball", get(crate::workspaces_export::tarball_workspace))
        .route("/edit_copilot_config", post(edit_copilot_config))
        .route(
            "/settings_document",
            get(crate::workspace_settings_document::get_settings_document)
                .post(crate::workspace_settings_document::apply_settings_document),
        )
        .route("/get_copilot_info", get(get_copilot_info))
        .route("/critical_alerts", get(get_critical_alerts))
        .route(
            "/critical_alerts/{id}/acknowledge",
            post(acknowledge_critical_alert),
        )
        .route(
            "/critical_alerts/acknowledge_all",
            post(acknowledge_all_critical_alerts),
        )
        .route("/critical_alerts/mute", post(mute_critical_alerts));

    #[cfg(feature = "oauth2")]
    let router = router.route("/connect_slack", post(workspace_connect_slack));

    #[cfg(all(feature = "stripe", feature = "enterprise"))]
    {
        crate::stripe_oss::add_stripe_routes(router)
    }

    #[cfg(not(feature = "stripe"))]
    router
}

pub(crate) async fn edit_copilot_config(
    authed: ApiAuthed,
    Extension(db): Extension<DB>,
    Path(w_id): Path<String>,
    Json(ai_config): Json<AIConfig>,
) -> JsonResult<EditCopilotConfigResponse> {
    require_admin(authed.is_admin, &authed.username)?;

    if let Some(ref custom_prompts) = ai_config.custom_prompts {
        for (mode, prompt) in custom_prompts.iter() {
            if prompt.len() > MAX_CUSTOM_PROMPT_LENGTH {
                return Err(Error::BadRequest(format!(
                    "Custom prompt for mode '{}' exceeds maximum length of {} characters (current: {})",
                    mode,
                    MAX_CUSTOM_PROMPT_LENGTH,
                    prompt.len()
                )));
            }
        }
    }

    ai_config.validate_model_pricing()?;
    ai_config.validate_token_limits()?;
    ai_config.validate_sessions_retention()?;

    let mut tx = db.begin().await?;

    sqlx::query!(
        "UPDATE workspace_settings SET ai_config = $1 WHERE workspace_id = $2",
        sqlx::types::Json(&ai_config) as sqlx::types::Json<&AIConfig>,
        &w_id
    )
    .execute(&mut *tx)
    .await?;

    invalidate_ai_request_cache_for_workspace(&w_id);

    audit_log(
        &mut *tx,
        &authed,
        "workspaces.edit_copilot_config",
        ActionKind::Update,
        &w_id,
        Some(&authed.email),
        Some([("ai_config", &format!("{:?}", ai_config)[..])].into()),
    )
    .await?;
    tx.commit().await?;

    handle_deployment_metadata(
        &authed.email,
        &authed.username,
        &db,
        &w_id,
        DeployedObject::Settings { setting_type: "ai_config".to_string() },
        Some("AI configuration updated".to_string()),
        false,
        None,
    )
    .await?;

    let workspace_has_config = ai_config.has_providers();
    let copilot_disabled = ai_config.copilot_disabled;
    let sessions_storage_disabled = ai_config.sessions_storage_disabled;
    let sessions_retention_days = ai_config.sessions_retention_days;
    let web_search = ai_config.web_search.clone();
    let workspace_prompts = ai_config.custom_prompts.clone();
    let workspace_models_in_flows_disabled = ai_config.workspace_models_in_flows_disabled;
    let instance_ai_config =
        sqlx::query_scalar!("SELECT value FROM global_settings WHERE name = 'ai_config'")
            .fetch_optional(&db)
            .await?;
    let settings_state =
        build_copilot_settings_state(workspace_has_config, instance_ai_config.as_ref());
    // A provider-less instance config (e.g. `{}`) is unconfigured, same as build_copilot_settings_state
    // treats it — so it must not shadow the free-tier fallback here either.
    let instance_config_with_providers = instance_ai_config
        .as_ref()
        .and_then(|v| serde_json::from_value::<AIConfig>(v.clone()).ok())
        .filter(|c| c.has_providers());
    let mut effective_ai_config = if workspace_has_config {
        let mut config = ai_config;
        attach_custom_ai_reasoning_levels(&db, &mut config, &w_id).await?;
        config
    } else if let Some(mut instance_config) = instance_config_with_providers {
        attach_custom_ai_reasoning_levels(&db, &mut instance_config, "admins").await?;
        instance_config
    } else if let Some(free_config) =
        crate::ai_free_tier_oss::free_tier_copilot_config(&db, &authed.email).await?
    {
        // Same fallback as get_copilot_info: with nothing configured, surface Windmill's free
        // tier (EE-only) so clearing a workspace provider activates it immediately, instead of
        // returning an empty config that disables AI until the next page reload re-fetches it.
        free_config
    } else {
        AIConfig::default()
    };
    effective_ai_config.copilot_disabled = copilot_disabled;
    effective_ai_config.sessions_storage_disabled = sessions_storage_disabled;
    effective_ai_config.sessions_retention_days = sessions_retention_days;
    effective_ai_config.web_search = web_search;
    effective_ai_config.custom_prompts = layered_prompts(
        instance_ai_config
            .as_ref()
            .and_then(|v| v.get("custom_prompts").cloned())
            .and_then(|v| serde_json::from_value(v).ok()),
        workspace_prompts,
    );
    effective_ai_config.workspace_models_in_flows_disabled |= workspace_models_in_flows_disabled;

    Ok(Json(EditCopilotConfigResponse {
        effective_ai_config,
        has_instance_ai_config: settings_state.has_instance_ai_config,
        uses_instance_ai_config: settings_state.uses_instance_ai_config,
        instance_ai_summary: settings_state.instance_ai_summary,
    }))
}

#[derive(Serialize)]
pub(crate) struct EditCopilotConfigResponse {
    effective_ai_config: AIConfig,
    has_instance_ai_config: bool,
    uses_instance_ai_config: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    instance_ai_summary: Option<InstanceAISummary>,
}

async fn get_copilot_info(
    authed: ApiAuthed,
    Extension(db): Extension<DB>,
    Path(w_id): Path<String>,
) -> JsonResult<AIConfig> {
    let workspace_ai_config = sqlx::query_scalar!(
        "SELECT ai_config as \"ai_config: sqlx::types::Json<AIConfig>\" FROM workspace_settings WHERE workspace_id = $1",
        &w_id
    )
    .fetch_one(&db)
    .await
    .map_err(|e| {
        Error::internal_err(format!(
            "getting ai config: {e:#}"
        ))
    })?;

    let copilot_disabled = workspace_ai_config
        .as_ref()
        .is_some_and(|c| c.0.copilot_disabled);
    let sessions_storage_disabled = workspace_ai_config
        .as_ref()
        .is_some_and(|c| c.0.sessions_storage_disabled);
    let sessions_retention_days = workspace_ai_config
        .as_ref()
        .and_then(|c| c.0.sessions_retention_days);
    let web_search = workspace_ai_config
        .as_ref()
        .and_then(|c| c.0.web_search.clone());
    let workspace_prompts = workspace_ai_config
        .as_ref()
        .and_then(|c| c.0.custom_prompts.clone());
    let workspace_models_in_flows_disabled = workspace_ai_config
        .as_ref()
        .is_some_and(|c| c.0.workspace_models_in_flows_disabled);
    let instance_config =
        sqlx::query_scalar!("SELECT value FROM global_settings WHERE name = 'ai_config'")
            .fetch_optional(&db)
            .await?
            .and_then(|v| serde_json::from_value::<AIConfig>(v).ok());
    let instance_prompts = instance_config
        .as_ref()
        .and_then(|c| c.custom_prompts.clone());
    let instance_config = instance_config
        // A provider-less instance config (e.g. `{}`) is unconfigured; don't let it shadow the
        // free-tier fallback, matching the proxy and edit_copilot_config paths.
        .filter(|c| c.has_providers());
    let mut effective =
        if let Some(workspace_ai_config) = workspace_ai_config.filter(|c| c.0.has_providers()) {
            let mut config = workspace_ai_config.0;
            attach_custom_ai_reasoning_levels(&db, &mut config, &w_id).await?;
            config
        } else if let Some(mut instance_config) = instance_config {
            attach_custom_ai_reasoning_levels(&db, &mut instance_config, "admins").await?;
            instance_config
        } else if let Some(free_config) =
            crate::ai_free_tier_oss::free_tier_copilot_config(&db, &authed.email).await?
        {
            // Nothing configured: fall back to Windmill's free tier (EE-only). The config
            // carries a `free_tier` marker even once the user's grant is spent — with no
            // providers, but telling the client *why* AI is off.
            free_config
        } else {
            AIConfig::default()
        };
    effective.copilot_disabled = copilot_disabled;
    effective.sessions_storage_disabled = sessions_storage_disabled;
    effective.sessions_retention_days = sessions_retention_days;
    effective.web_search = web_search;
    effective.custom_prompts = layered_prompts(instance_prompts, workspace_prompts);
    effective.workspace_models_in_flows_disabled |= workspace_models_in_flows_disabled;
    Ok(Json(effective))
}

/// The instance's prompts apply in every workspace, whoever provides its models; a workspace's
/// own prompt for a mode follows the instance's.
fn layered_prompts(
    instance: Option<std::collections::HashMap<String, String>>,
    workspace: Option<std::collections::HashMap<String, String>>,
) -> Option<std::collections::HashMap<String, String>> {
    let mut prompts = std::collections::HashMap::<String, String>::new();
    for (mode, prompt) in instance.into_iter().chain(workspace).flatten() {
        let prompt = prompt.trim();
        if prompt.is_empty() {
            continue;
        }
        prompts
            .entry(mode)
            .and_modify(|base| *base = format!("{base}\n\n{prompt}"))
            .or_insert_with(|| prompt.to_string());
    }
    (!prompts.is_empty()).then_some(prompts)
}

#[cfg(feature = "enterprise")]
pub async fn get_critical_alerts(
    Extension(db): Extension<DB>,
    Path(w_id): Path<String>,
    authed: ApiAuthed,
    Query(params): Query<crate::utils::AlertQueryParams>,
) -> JsonResult<serde_json::Value> {
    require_admin_or_devops(
        authed.is_admin,
        &authed.username,
        &authed.email,
        authed.job_id.is_some(),
        authed.super_admin_withheld,
        &db,
    )
    .await?;

    crate::utils::get_critical_alerts(db, params, Some(w_id)).await
}

#[cfg(not(feature = "enterprise"))]
pub async fn get_critical_alerts() -> Error {
    Error::NotFound("Critical Alerts require EE".to_string())
}

#[cfg(feature = "enterprise")]
pub async fn acknowledge_critical_alert(
    Extension(db): Extension<DB>,
    Path((w_id, id)): Path<(String, i32)>,
    authed: ApiAuthed,
) -> Result<String> {
    require_admin_or_devops(
        authed.is_admin,
        &authed.username,
        &authed.email,
        authed.job_id.is_some(),
        authed.super_admin_withheld,
        &db,
    )
    .await?;
    crate::utils::acknowledge_critical_alert(db, Some(w_id), id).await
}

#[cfg(not(feature = "enterprise"))]
pub async fn acknowledge_critical_alert() -> Error {
    Error::NotFound("Critical Alerts require EE".to_string())
}

#[cfg(feature = "enterprise")]
pub async fn acknowledge_all_critical_alerts(
    Extension(db): Extension<DB>,
    Path(w_id): Path<String>,
    authed: ApiAuthed,
) -> Result<String> {
    require_admin(authed.is_admin, &authed.username)?;
    crate::utils::acknowledge_all_critical_alerts(db, Some(w_id)).await
}

#[cfg(not(feature = "enterprise"))]
pub async fn acknowledge_all_critical_alerts() -> Error {
    Error::NotFound("Critical Alerts require EE".to_string())
}

#[cfg(feature = "enterprise")]
#[derive(Deserialize)]
pub struct MuteCriticalAlertRequest {
    pub mute_critical_alerts: Option<bool>,
}

#[cfg(feature = "enterprise")]
pub(crate) async fn mute_critical_alerts(
    Extension(db): Extension<DB>,
    Path(w_id): Path<String>,
    authed: ApiAuthed,
    Json(m_r): Json<MuteCriticalAlertRequest>,
) -> Result<String> {
    require_admin(authed.is_admin, &authed.username)?;

    let mute_alerts = m_r.mute_critical_alerts.unwrap_or(false);

    if mute_alerts {
        sqlx::query!(
            "UPDATE alerts SET acknowledged_workspace = true, acknowledged = true WHERE workspace_id = $1",
            &w_id
        )
    .execute(&db)
    .await?;
    }

    sqlx::query!(
        "UPDATE workspace_settings SET mute_critical_alerts = $1 WHERE workspace_id = $2",
        mute_alerts,
        &w_id
    )
    .execute(&db)
    .await?;

    handle_deployment_metadata(
        &authed.email,
        &authed.username,
        &db,
        &w_id,
        DeployedObject::Settings { setting_type: "critical_alerts".to_string() },
        None,
        false,
        None,
    )
    .await?;

    Ok(format!(
        "Updated mute criticital alert ui settings for workspace: {}",
        &w_id
    ))
}

#[cfg(not(feature = "enterprise"))]
pub async fn mute_critical_alerts() -> Error {
    Error::NotFound("Critical Alerts require EE".to_string())
}
