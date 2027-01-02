use std::collections::{HashMap, HashSet};

use windmill_api_auth::{require_super_admin, ApiAuthed};
use windmill_common::DB;

use crate::workspaces::{
    archive_workspace_impl, check_w_id_conflict, CREATE_WORKSPACE_REQUIRE_SUPERADMIN,
};

use axum::extract::Query;
use axum::{
    extract::{Extension, Path},
    Json,
};

use sqlx::{Postgres, Transaction};
use tracing::info;
use windmill_audit::audit_oss::audit_log;
use windmill_audit::ActionKind;

use windmill_common::pg_params::typed;
use windmill_common::worker::CLOUD_HOSTED;

use windmill_common::{
    db::UserDB,
    error::{Error, Result},
    utils::require_admin,
    workspaces::{DataTable, DEV_WORKSPACE_LOCK_RULE_NAME},
};
use windmill_queue::schedule::{get_schedule_opt, push_scheduled_job};

use serde::Deserialize;

#[derive(Deserialize)]
pub(crate) struct ChangeWorkspaceId {
    new_id: String,
    new_name: String,
}

pub(crate) async fn change_workspace_id(
    authed: ApiAuthed,
    Path(old_id): Path<String>,
    Extension(db): Extension<DB>,
    Json(rw): Json<ChangeWorkspaceId>,
) -> Result<String> {
    if *CLOUD_HOSTED && !windmill_api_auth::is_super_admin_authed(&db, &authed).await? {
        return Err(Error::BadRequest(
            "This feature is not available on the cloud".to_string(),
        ));
    }

    if *CREATE_WORKSPACE_REQUIRE_SUPERADMIN {
        require_super_admin(&db, &authed).await?;
    } else {
        require_admin(authed.is_admin, &authed.username)?;
    }

    // An isolating fork's objects live under a prefix derived from its id: under a new id it
    // would see none of them, and descendants would lose them from their read-through.
    let isolates_storage = sqlx::query_scalar!(
        "SELECT EXISTS (SELECT 1 FROM fork_storage_namespace WHERE workspace_id = $1)",
        &old_id
    )
    .fetch_one(&db)
    .await?
    .unwrap_or(false);
    if isolates_storage {
        return Err(Error::BadRequest(
            "This workspace isolates its object storage from its parent under a prefix derived \
             from its id, so its id cannot be changed"
                .to_string(),
        ));
    }

    // An HTTP secret store reference reads the key derived from its workspace id.
    let http_store_refs: bool = sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM variable WHERE workspace_id = $1 AND is_secret \
         AND starts_with(value, '$http_store:'))",
    )
    .bind(&old_id)
    .fetch_one(&db)
    .await?;
    if http_store_refs {
        return Err(Error::BadRequest(
            "This workspace has secret variables that reference the external HTTP secret store by \
             a key derived from its id, so its id cannot be changed. Delete them, change the id, \
             then recreate them once the store holds the keys for the new id."
                .to_string(),
        ));
    }

    let mut tx = db.begin().await?;

    // The settings copy below carries every data table entry to the new id, which fork cleanup of
    // the old id cannot see until this commits: without the lock it could drop a copy the renamed
    // workspace goes on using. Before the pairing lock, as forking takes the two in that order.
    windmill_common::workspaces::lock_fork_datatables(&mut tx, &old_id).await?;

    // A rename rewrites the workspace's dev flag and reparents its children, so it decides on the
    // same state the pairing handlers do: without this lock a concurrent create/attach could commit
    // an active dev workspace under the shell this rename is about to archive. Both ids, since the
    // rename moves the chain from one to the other.
    crate::workspaces::lock_dev_pairing(&mut tx, &[&old_id, &rw.new_id]).await?;

    let renames_fork = sqlx::query_scalar::<_, bool>(
        "SELECT parent_workspace_id IS NOT NULL OR is_fork FROM workspace WHERE id = $1",
    )
    .bind(&old_id)
    .fetch_optional(&mut *tx)
    .await?
    .unwrap_or(false);
    check_w_id_conflict(&mut tx, &rw.new_id, renames_fork).await?;
    delete_leftover_rows(&mut tx, &rw.new_id).await?;

    info!(
        "Changing workspace id from {} to {} (move and archive approach)",
        old_id, rw.new_id
    );

    // Create new workspace with new id and name. Fork lineage AND the dev designation are preserved
    // from the source row, not inferred from the new id's prefix: a prefix-less fork (a dev or
    // detached-dev workspace) would otherwise be silently promoted to a root workspace, and a dev
    // would lose its flag — leaving its prod locked with no canonical dev. Promoting out of a fork is
    // a separate, explicit action — a rename never does it implicitly.
    info!("Creating new workspace row");
    let old = sqlx::query!(
        r#"SELECT (parent_workspace_id IS NOT NULL) AS "has_parent!", is_dev_workspace
           FROM workspace WHERE id = $1"#,
        &old_id
    )
    .fetch_optional(&mut *tx)
    .await?;
    let new_is_fork = old.as_ref().map(|o| o.has_parent).unwrap_or(false);
    let new_is_dev = new_is_fork && old.as_ref().map(|o| o.is_dev_workspace).unwrap_or(false);
    // Neutralize the old row's dev flag BEFORE inserting the new one: the move-and-archive archives
    // the old row only later, so without this the new dev row and the not-yet-archived old dev row
    // would momentarily both be active under the same parent and trip the one-dev-per-parent index.
    if new_is_dev {
        sqlx::query!(
            "UPDATE workspace SET is_dev_workspace = false WHERE id = $1",
            &old_id
        )
        .execute(&mut *tx)
        .await?;
    }
    sqlx::query!(
        "INSERT INTO workspace (id, name, owner, deleted, premium, parent_workspace_id, is_dev_workspace, dev_workspace_label, created_by)
         SELECT $1, $2, owner, false, premium,
                CASE WHEN $4 THEN parent_workspace_id ELSE NULL END, $5,
                CASE WHEN $5 THEN dev_workspace_label ELSE NULL END, created_by
         FROM workspace WHERE id = $3",
        &rw.new_id,
        &rw.new_name,
        &old_id,
        new_is_fork,
        new_is_dev
    )
    .execute(&mut *tx)
    .await?;
    // Every `wm-fork-` id is a fork: renaming a dev workspace onto one keeps it a fork once detached.
    sqlx::query(
        "UPDATE workspace
         SET is_fork = (SELECT is_fork FROM workspace WHERE id = $2) OR starts_with($1, 'wm-fork-')
         WHERE id = $1",
    )
    .bind(&rw.new_id)
    .bind(&old_id)
    .execute(&mut *tx)
    .await?;

    // Duplicate workspace settings (keep copy in old workspace for reference)
    info!("Duplicating workspace_settings table");
    sqlx::query!(
        "INSERT INTO workspace_settings (workspace_id, slack_team_id, slack_name, slack_command_script, slack_email, customer_id, plan, webhook, webhook_events, ai_config, large_file_storage, git_sync, default_app, default_scripts, deploy_ui, mute_critical_alerts, color, operator_settings, role_overrides, teams_command_script, teams_team_id, teams_team_name, git_app_installations, git_credentials, ducklake, dbt_warehouses, slack_oauth_client_id, slack_oauth_client_secret, slack_signing_secret, datatable, teams_team_guid, auto_invite, error_handler, success_handler, public_app_execution_limit_per_minute, error_handler_fallback_to_instance_alerts, guest_jwt_public_key, guest_jwt_jwks_url, add_admins_and_developers_to_forks, remote_deploy_target, remote_deploy_target_changed_at, variable_expiration_handler, post_fork_script, slack_app_id, slack_connection_kind, slack_confirm_by) SELECT $1, slack_team_id, slack_name, slack_command_script, slack_email, customer_id, plan, webhook, webhook_events, ai_config, large_file_storage, git_sync, default_app, default_scripts, deploy_ui, mute_critical_alerts, color, operator_settings, role_overrides, teams_command_script, teams_team_id, teams_team_name, git_app_installations, git_credentials, ducklake, dbt_warehouses, slack_oauth_client_id, slack_oauth_client_secret, slack_signing_secret, datatable, teams_team_guid, auto_invite, error_handler, success_handler, public_app_execution_limit_per_minute, error_handler_fallback_to_instance_alerts, guest_jwt_public_key, guest_jwt_jwks_url, add_admins_and_developers_to_forks, remote_deploy_target, remote_deploy_target_changed_at, variable_expiration_handler, post_fork_script, slack_app_id, slack_connection_kind, slack_confirm_by FROM workspace_settings WHERE workspace_id = $2",
        &rw.new_id,
        &old_id
    )
    .execute(&mut *tx)
    .await?;

    // The managed git-sync webhooks deliver to /api/w/{old_id}/... — a URL the
    // renamed workspace no longer answers on (the old id is archived and the
    // receiver skips it). Strip the webhook fields from the new row so polling
    // resumes at the normal interval and the next settings save re-registers a
    // hook with the new URL; the stale hooks are deleted after commit.
    #[allow(unused_mut)]
    let mut stale_webhooks: Vec<(String, i64)> = Vec::new();
    if let Some(git_sync) = sqlx::query_scalar!(
        "SELECT git_sync FROM workspace_settings WHERE workspace_id = $1",
        &rw.new_id
    )
    .fetch_optional(&mut *tx)
    .await?
    .flatten()
    {
        if let Ok(mut settings) = serde_json::from_value::<
            windmill_common::workspaces::WorkspaceGitSyncSettings,
        >(git_sync)
        {
            let mut changed = false;
            for r in settings.repositories.iter_mut() {
                if let Some(ap) = r.auto_pull.as_mut() {
                    if let Some(hook) = ap.webhook_id {
                        stale_webhooks.push((r.git_repo_resource_path.clone(), hook));
                    }
                    changed |= ap.webhook_id.is_some()
                        || ap.webhook_secret.is_some()
                        || ap.webhook_url.is_some()
                        || ap.webhook_error.is_some();
                    ap.webhook_id = None;
                    ap.webhook_secret = None;
                    ap.webhook_url = None;
                    ap.webhook_error = None;
                }
            }
            if changed {
                let serialized = serde_json::to_value(&settings)
                    .map_err(|e| Error::internal_err(e.to_string()))?;
                sqlx::query!(
                    "UPDATE workspace_settings SET git_sync = $1 WHERE workspace_id = $2",
                    serialized,
                    &rw.new_id
                )
                .execute(&mut *tx)
                .await?;
            }
        }
    }

    info!("Duplicating workspace_key table");
    sqlx::query!(
        "INSERT INTO workspace_key SELECT $1, kind, key FROM workspace_key WHERE workspace_id = $2",
        &rw.new_id,
        &old_id
    )
    .execute(&mut *tx)
    .await?;

    info!("Updating workspace_env table");
    sqlx::query!(
        "UPDATE workspace_env SET workspace_id = $1 WHERE workspace_id = $2",
        &rw.new_id,
        &old_id
    )
    .execute(&mut *tx)
    .await?;

    info!("Updating guest_activity table");
    sqlx::query("UPDATE guest_activity SET workspace_id = $1 WHERE workspace_id = $2")
        .bind(&rw.new_id)
        .bind(&old_id)
        .execute(&mut *tx)
        .await?;

    info!("Updating workspace_invite table");
    sqlx::query!(
        "UPDATE workspace_invite SET workspace_id = $1 WHERE workspace_id = $2",
        &rw.new_id,
        &old_id
    )
    .execute(&mut *tx)
    .await?;

    sqlx::query!(
        "UPDATE role_seat SET workspace_id = $1 WHERE workspace_id = $2",
        &rw.new_id,
        &old_id
    )
    .execute(&mut *tx)
    .await?;

    info!("Updating account table");
    sqlx::query!(
        "UPDATE account SET workspace_id = $1 WHERE workspace_id = $2",
        &rw.new_id,
        &old_id
    )
    .execute(&mut *tx)
    .await?;

    info!("Updating app table");
    sqlx::query!(
        "UPDATE app SET workspace_id = $1 WHERE workspace_id = $2",
        &rw.new_id,
        &old_id
    )
    .execute(&mut *tx)
    .await?;

    info!("Updating capture table");
    sqlx::query!(
        "UPDATE capture SET workspace_id = $1 WHERE workspace_id = $2",
        &rw.new_id,
        &old_id
    )
    .execute(&mut *tx)
    .await?;

    info!("Updating capture_config table");
    sqlx::query!(
        "UPDATE capture_config SET workspace_id = $1 WHERE workspace_id = $2",
        &rw.new_id,
        &old_id
    )
    .execute(&mut *tx)
    .await?;

    info!("Updating http_trigger table");
    sqlx::query!(
        "UPDATE http_trigger SET workspace_id = $1 WHERE workspace_id = $2",
        &rw.new_id,
        &old_id
    )
    .execute(&mut *tx)
    .await?;

    info!("Updating mcp_toolset table");
    sqlx::query!(
        "UPDATE mcp_toolset SET workspace_id = $1 WHERE workspace_id = $2",
        &rw.new_id,
        &old_id
    )
    .execute(&mut *tx)
    .await?;

    info!("Updating websocket_trigger table");
    sqlx::query!(
        "UPDATE websocket_trigger SET workspace_id = $1 WHERE workspace_id = $2",
        &rw.new_id,
        &old_id
    )
    .execute(&mut *tx)
    .await?;

    info!("Updating kafka_trigger table");
    sqlx::query!(
        "UPDATE kafka_trigger SET workspace_id = $1 WHERE workspace_id = $2",
        &rw.new_id,
        &old_id
    )
    .execute(&mut *tx)
    .await?;

    info!("Updating nats_trigger table");
    sqlx::query!(
        "UPDATE nats_trigger SET workspace_id = $1 WHERE workspace_id = $2",
        &rw.new_id,
        &old_id
    )
    .execute(&mut *tx)
    .await?;

    info!("Updating postgres_trigger table");
    sqlx::query!(
        "UPDATE postgres_trigger SET workspace_id = $1 WHERE workspace_id = $2",
        &rw.new_id,
        &old_id
    )
    .execute(&mut *tx)
    .await?;

    info!("Updating mqtt_trigger table");
    sqlx::query!(
        "UPDATE mqtt_trigger SET workspace_id = $1 WHERE workspace_id = $2",
        &rw.new_id,
        &old_id
    )
    .execute(&mut *tx)
    .await?;

    info!("Updating amqp_trigger table");
    sqlx::query!(
        "UPDATE amqp_trigger SET workspace_id = $1 WHERE workspace_id = $2",
        &rw.new_id,
        &old_id
    )
    .execute(&mut *tx)
    .await?;

    info!("Updating gcp_trigger table");
    sqlx::query!(
        "UPDATE gcp_trigger SET workspace_id = $1 WHERE workspace_id = $2",
        &rw.new_id,
        &old_id
    )
    .execute(&mut *tx)
    .await?;

    info!("Updating sqs_trigger table");
    sqlx::query!(
        "UPDATE sqs_trigger SET workspace_id = $1 WHERE workspace_id = $2",
        &rw.new_id,
        &old_id
    )
    .execute(&mut *tx)
    .await?;

    info!("Updating email_trigger table");
    sqlx::query!(
        "UPDATE email_trigger SET workspace_id = $1 WHERE workspace_id = $2",
        &rw.new_id,
        &old_id
    )
    .execute(&mut *tx)
    .await?;

    info!("Updating native_trigger table");
    sqlx::query!(
        "UPDATE native_trigger SET workspace_id = $1 WHERE workspace_id = $2",
        &rw.new_id,
        &old_id
    )
    .execute(&mut *tx)
    .await?;

    info!("Updating dependency_map table");
    sqlx::query!(
        "UPDATE dependency_map SET workspace_id = $1 WHERE workspace_id = $2",
        &rw.new_id,
        &old_id
    )
    .execute(&mut *tx)
    .await?;

    info!("Updating macro_definition table");
    sqlx::query!(
        "UPDATE macro_definition SET workspace_id = $1 WHERE workspace_id = $2",
        &rw.new_id,
        &old_id
    )
    .execute(&mut *tx)
    .await?;

    info!("Updating macro_usage table");
    sqlx::query!(
        "UPDATE macro_usage SET workspace_id = $1 WHERE workspace_id = $2",
        &rw.new_id,
        &old_id
    )
    .execute(&mut *tx)
    .await?;

    info!("Updating deployment_metadata table");
    sqlx::query!(
        "UPDATE deployment_metadata SET workspace_id = $1 WHERE workspace_id = $2",
        &rw.new_id,
        &old_id
    )
    .execute(&mut *tx)
    .await?;

    info!("Updating draft table");
    sqlx::query!(
        "UPDATE draft SET workspace_id = $1 WHERE workspace_id = $2",
        &rw.new_id,
        &old_id
    )
    .execute(&mut *tx)
    .await?;
    sqlx::query!(
        "UPDATE draft_move SET workspace_id = $1 WHERE workspace_id = $2",
        &rw.new_id,
        &old_id
    )
    .execute(&mut *tx)
    .await?;

    info!("Updating favorite table");
    sqlx::query!(
        "UPDATE favorite SET workspace_id = $1 WHERE workspace_id = $2",
        &rw.new_id,
        &old_id
    )
    .execute(&mut *tx)
    .await?;

    info!("Updating recent_run_hidden_item table");
    sqlx::query("UPDATE recent_run_hidden_item SET workspace_id = $1 WHERE workspace_id = $2")
        .bind(&rw.new_id)
        .bind(&old_id)
        .execute(&mut *tx)
        .await?;

    // Duplicate flow table rows (FK constraint requires insert then delete)
    info!("Duplicating flow table rows");
    sqlx::query!(
        "INSERT INTO flow
            (workspace_id, path, summary, description, archived, extra_perms, dependency_job, tag, ws_error_handler_muted, dedicated_worker, timeout, visible_to_runner_only, on_behalf_of, on_behalf_of_email, concurrency_key, versions, value, schema, edited_by, edited_at, lock_error_logs, job_token_scopes)
        SELECT $1, path, summary, description, archived, extra_perms, dependency_job, tag, ws_error_handler_muted, dedicated_worker, timeout, visible_to_runner_only, on_behalf_of, on_behalf_of_email, concurrency_key, versions, value, schema, edited_by, edited_at, lock_error_logs, job_token_scopes
            FROM flow WHERE workspace_id = $2",
        &rw.new_id,
        &old_id
    )
    .execute(&mut *tx)
    .await?;

    info!("Updating flow_version table");
    sqlx::query!(
        "UPDATE flow_version SET workspace_id = $1 WHERE workspace_id = $2",
        &rw.new_id,
        &old_id
    )
    .execute(&mut *tx)
    .await?;

    info!("Updating workspace_runnable_dependencies table");
    sqlx::query!(
        "UPDATE workspace_runnable_dependencies SET workspace_id = $1 WHERE workspace_id = $2",
        &rw.new_id,
        &old_id
    )
    .execute(&mut *tx)
    .await?;

    info!("Updating workspace_dependencies table");
    sqlx::query!(
        "UPDATE workspace_dependencies SET workspace_id = $1 WHERE workspace_id = $2",
        &rw.new_id,
        &old_id
    )
    .execute(&mut *tx)
    .await?;

    info!("Updating workspace_diff table");
    sqlx::query!(
        "UPDATE workspace_diff SET source_workspace_id = $1 WHERE source_workspace_id = $2",
        &rw.new_id,
        &old_id
    )
    .execute(&mut *tx)
    .await?;
    sqlx::query!(
        "UPDATE workspace_diff SET fork_workspace_id = $1 WHERE fork_workspace_id = $2",
        &rw.new_id,
        &old_id
    )
    .execute(&mut *tx)
    .await?;

    info!("Updating workspace_diff_full_scan table");
    sqlx::query!(
        "UPDATE workspace_diff_full_scan SET source_workspace_id = $1 WHERE source_workspace_id = $2",
        &rw.new_id,
        &old_id
    )
    .execute(&mut *tx)
    .await?;
    sqlx::query!(
        "UPDATE workspace_diff_full_scan SET fork_workspace_id = $1 WHERE fork_workspace_id = $2",
        &rw.new_id,
        &old_id
    )
    .execute(&mut *tx)
    .await?;

    info!("Updating workspace_fork_deployment_request table");
    sqlx::query!(
        "UPDATE workspace_fork_deployment_request SET source_workspace_id = $1 WHERE source_workspace_id = $2",
        &rw.new_id,
        &old_id
    )
    .execute(&mut *tx)
    .await?;
    sqlx::query!(
        "UPDATE workspace_fork_deployment_request SET fork_workspace_id = $1 WHERE fork_workspace_id = $2",
        &rw.new_id,
        &old_id
    )
    .execute(&mut *tx)
    .await?;

    // Re-parent child forks: any fork whose parent_workspace_id was the old id
    // must follow the renamed parent to the new id, otherwise it is left
    // pointing at the soft-deleted old shell (whose data has moved here).
    info!("Re-parenting child forks to the new workspace id");
    let reparented_children: Vec<String> = sqlx::query_scalar!(
        "UPDATE workspace SET parent_workspace_id = $1 WHERE parent_workspace_id = $2 RETURNING id",
        &rw.new_id,
        &old_id
    )
    .fetch_all(&mut *tx)
    .await?;

    // A fork's data table entry names the workspace that governs it by id, so the rename has to
    // follow there too — anywhere, not just in the reparented children: a detached workspace can
    // point at this one without being its fork. Left behind, the pointer resolves to the archived
    // shell and every job through it stops. A clone's `governed_by` names it the same way.
    info!("Re-pointing data table references to the new workspace id");
    sqlx::query!(
        r#"UPDATE workspace_settings ws
           SET datatable = (
               SELECT jsonb_set(ws.datatable, '{datatables}', jsonb_object_agg(
                   dt.key,
                   (SELECT CASE WHEN r.v->'governed_by'->>'workspace_id' = $2
                               THEN jsonb_set(r.v, '{governed_by,workspace_id}', to_jsonb($1::text))
                               ELSE r.v END
                    FROM (SELECT CASE WHEN dt.value->'reference'->>'workspace_id' = $2
                                     THEN jsonb_set(dt.value, '{reference,workspace_id}', to_jsonb($1::text))
                                     ELSE dt.value END AS v) r)
               ))
               FROM jsonb_each(ws.datatable->'datatables') dt
           )
           WHERE jsonb_typeof(ws.datatable->'datatables') = 'object'
             AND (ws.datatable::text LIKE '%"reference"%'
                  OR ws.datatable::text LIKE '%"governed_by"%')"#,
        &rw.new_id,
        &old_id,
    )
    .execute(&mut *tx)
    .await?;

    info!("Updating workspace_protection_rule table");
    sqlx::query!(
        "UPDATE workspace_protection_rule SET workspace_id = $1 WHERE workspace_id = $2",
        &rw.new_id,
        &old_id
    )
    .execute(&mut *tx)
    .await?;

    info!("Updating workspace_integrations table");
    sqlx::query!(
        "UPDATE workspace_integrations SET workspace_id = $1 WHERE workspace_id = $2",
        &rw.new_id,
        &old_id
    )
    .execute(&mut *tx)
    .await?;

    info!("Updating ai_agent_memory table");
    sqlx::query!(
        "UPDATE ai_agent_memory SET workspace_id = $1 WHERE workspace_id = $2",
        &rw.new_id,
        &old_id
    )
    .execute(&mut *tx)
    .await?;

    info!("Updating flow_conversation table");
    sqlx::query!(
        "UPDATE flow_conversation SET workspace_id = $1 WHERE workspace_id = $2",
        &rw.new_id,
        &old_id
    )
    .execute(&mut *tx)
    .await?;

    info!("Updating mcp_oauth_refresh_token table");
    sqlx::query!(
        "UPDATE mcp_oauth_refresh_token SET workspace_id = $1 WHERE workspace_id = $2",
        &rw.new_id,
        &old_id
    )
    .execute(&mut *tx)
    .await?;

    info!("Updating mcp_oauth_server_code table");
    sqlx::query!(
        "UPDATE mcp_oauth_server_code SET workspace_id = $1 WHERE workspace_id = $2",
        &rw.new_id,
        &old_id
    )
    .execute(&mut *tx)
    .await?;

    info!("Duplicating skip_workspace_diff_tally table");
    sqlx::query!(
        "INSERT INTO skip_workspace_diff_tally SELECT $1, added_at FROM skip_workspace_diff_tally WHERE workspace_id = $2",
        &rw.new_id,
        &old_id
    )
    .execute(&mut *tx)
    .await?;

    info!("Updating asset table");
    sqlx::query!(
        "UPDATE asset SET workspace_id = $1 WHERE workspace_id = $2",
        &rw.new_id,
        &old_id
    )
    .execute(&mut *tx)
    .await?;

    info!("Updating flow_node table");
    sqlx::query!(
        "UPDATE flow_node SET workspace_id = $1 WHERE workspace_id = $2",
        &rw.new_id,
        &old_id
    )
    .execute(&mut *tx)
    .await?;

    info!("Deleting old flow rows");
    sqlx::query!("DELETE FROM flow WHERE workspace_id = $1", &old_id)
        .execute(&mut *tx)
        .await?;

    // Duplicate group_ with new workspace id (FK constraint)
    info!("Duplicating group_ table rows");
    sqlx::query!(
        "INSERT INTO group_ SELECT $1, name, summary, extra_perms FROM group_ WHERE workspace_id = $2",
        &rw.new_id,
        &old_id
    )
    .execute(&mut *tx)
    .await?;

    info!("Updating usr_to_group table");
    sqlx::query!(
        "UPDATE usr_to_group SET workspace_id = $1 WHERE workspace_id = $2",
        &rw.new_id,
        &old_id
    )
    .execute(&mut *tx)
    .await?;

    info!("Updating group_permission_history table");
    sqlx::query!(
        "UPDATE group_permission_history SET workspace_id = $1 WHERE workspace_id = $2",
        &rw.new_id,
        &old_id
    )
    .execute(&mut *tx)
    .await?;

    info!("Deleting old group_ rows");
    sqlx::query!("DELETE FROM group_ WHERE workspace_id = $1", &old_id)
        .execute(&mut *tx)
        .await?;

    // Duplicate folders with new workspace id (FK constraint)
    info!("Duplicating folder table rows");
    sqlx::query!(
        "INSERT INTO folder (name, workspace_id, display_name, owners, extra_perms, summary, edited_at, created_by, default_permissioned_as, labels) \
         SELECT name, $1, display_name, owners, extra_perms, summary, edited_at, created_by, default_permissioned_as, labels \
         FROM folder WHERE workspace_id = $2",
        &rw.new_id,
        &old_id
    )
    .execute(&mut *tx)
    .await?;

    info!("Updating folder_permission_history table");
    sqlx::query!(
        "UPDATE folder_permission_history SET workspace_id = $1 WHERE workspace_id = $2",
        &rw.new_id,
        &old_id
    )
    .execute(&mut *tx)
    .await?;

    info!("Deleting old folder rows");
    sqlx::query!("DELETE FROM folder WHERE workspace_id = $1", &old_id)
        .execute(&mut *tx)
        .await?;

    info!("Updating input table");
    sqlx::query!(
        "UPDATE input SET workspace_id = $1 WHERE workspace_id = $2",
        &rw.new_id,
        &old_id
    )
    .execute(&mut *tx)
    .await?;

    // Get enabled schedules and clear their queued jobs BEFORE moving jobs
    // This way we don't need to filter out scheduled jobs - they're already removed
    let enabled_schedule_paths: Vec<String> = sqlx::query_scalar!(
        "SELECT path FROM schedule WHERE workspace_id = $1 AND enabled = true",
        &old_id
    )
    .fetch_all(&mut *tx)
    .await?;

    info!(
        "Found {} enabled schedules, clearing their queued jobs",
        enabled_schedule_paths.len()
    );

    for schedule_path in &enabled_schedule_paths {
        windmill_queue::schedule::clear_schedule(&mut tx, schedule_path, &old_id).await?;
    }

    // Move queued jobs (not running) to new workspace using skip lock
    // Scheduled jobs were already cleared above, so no need to filter them
    info!("Moving v2_job_queue entries to new workspace");
    sqlx::query!(
        "UPDATE v2_job_queue SET workspace_id = $1
         WHERE id IN (
             SELECT id FROM v2_job_queue
             WHERE workspace_id = $2
             AND running = false
             AND id IN (SELECT id FROM v2_job WHERE workspace_id = $2 AND parent_job IS NULL)
             FOR UPDATE SKIP LOCKED
         )",
        &rw.new_id,
        &old_id
    )
    .execute(&mut *tx)
    .await?;

    info!("Updating v2_job table for moved queue entries");
    sqlx::query!(
        "UPDATE v2_job SET workspace_id = $1
         WHERE workspace_id = $2
         AND id IN (SELECT id FROM v2_job_queue WHERE workspace_id = $1)",
        &rw.new_id,
        &old_id
    )
    .execute(&mut *tx)
    .await?;

    info!("Updating job_perms table for migrated jobs");
    sqlx::query!(
        "UPDATE job_perms SET workspace_id = $1
         WHERE job_id IN (SELECT id FROM v2_job WHERE workspace_id = $1)",
        &rw.new_id
    )
    .execute(&mut *tx)
    .await?;

    sqlx::query!(
        "UPDATE job_token SET workspace_id = $1
         WHERE workspace_id = $2 AND job_id IN (SELECT id FROM v2_job WHERE workspace_id = $1)",
        &rw.new_id,
        &old_id
    )
    .execute(&mut *tx)
    .await?;

    info!("Updating raw_app table");
    sqlx::query!(
        "UPDATE raw_app SET workspace_id = $1 WHERE workspace_id = $2",
        &rw.new_id,
        &old_id
    )
    .execute(&mut *tx)
    .await?;

    info!("Deleting raw_script_temp table");
    sqlx::query!(
        "DELETE FROM raw_script_temp WHERE workspace_id = $1",
        &old_id
    )
    .execute(&mut *tx)
    .await?;

    info!("Updating resource table");
    sqlx::query!(
        "UPDATE resource SET workspace_id = $1 WHERE workspace_id = $2",
        &rw.new_id,
        &old_id
    )
    .execute(&mut *tx)
    .await?;

    info!("Updating resource_type table");
    sqlx::query!(
        "UPDATE resource_type SET workspace_id = $1 WHERE workspace_id = $2",
        &rw.new_id,
        &old_id
    )
    .execute(&mut *tx)
    .await?;

    info!("Updating schedule table");
    sqlx::query!(
        "UPDATE schedule SET workspace_id = $1 WHERE workspace_id = $2",
        &rw.new_id,
        &old_id
    )
    .execute(&mut *tx)
    .await?;

    info!("Updating script table");
    sqlx::query!(
        "UPDATE script SET workspace_id = $1 WHERE workspace_id = $2",
        &rw.new_id,
        &old_id
    )
    .execute(&mut *tx)
    .await?;

    // The dbt graph tables key on (workspace_id, script_hash) and follow the
    // script update by cascade. These two key on the JOB, so they follow the
    // jobs that moved — only queued ones do — the way `job_perms` just did.
    // Moving them wholesale would strand a completed run's retry state in a
    // workspace its job is not in, which reads as "no resumable run".
    info!("Updating dbt run state tables for migrated jobs");
    sqlx::query!(
        "UPDATE dbt_run_state SET workspace_id = $1
         WHERE workspace_id = $2 AND job_id IN (SELECT id FROM v2_job WHERE workspace_id = $1)",
        &rw.new_id,
        &old_id
    )
    .execute(&mut *tx)
    .await?;

    sqlx::query!(
        "UPDATE dbt_run_progress SET workspace_id = $1
         WHERE workspace_id = $2 AND job_id IN (SELECT id FROM v2_job WHERE workspace_id = $1)",
        &rw.new_id,
        &old_id
    )
    .execute(&mut *tx)
    .await?;

    info!("Updating token table");
    sqlx::query!(
        "UPDATE token SET workspace_id = $1 WHERE workspace_id = $2",
        &rw.new_id,
        &old_id
    )
    .execute(&mut *tx)
    .await?;

    info!("Updating usage table");
    sqlx::query!(
        "UPDATE usage SET id = $1 WHERE id = $2 AND is_workspace = true",
        &rw.new_id,
        &old_id
    )
    .execute(&mut *tx)
    .await?;

    info!("Duplicating usr table");
    sqlx::query!(
        "INSERT INTO usr (workspace_id, username, email, is_admin, created_at, operator, disabled, role, workspace_role, added_via) SELECT $1, username, email, is_admin, created_at, operator, disabled, role, workspace_role, added_via FROM usr WHERE workspace_id = $2",
        &rw.new_id,
        &old_id
    )
    .execute(&mut *tx)
    .await?;

    sqlx::query!(
        "UPDATE remote_deploy_token SET workspace_id = $1 WHERE workspace_id = $2",
        &rw.new_id,
        &old_id
    )
    .execute(&mut *tx)
    .await?;

    info!("Updating variable table");
    sqlx::query!(
        "UPDATE variable SET workspace_id = $1 WHERE workspace_id = $2",
        &rw.new_id,
        &old_id
    )
    .execute(&mut *tx)
    .await?;

    // Re-push jobs for enabled schedules in the new workspace (same transaction)
    info!(
        "Re-pushing jobs for {} enabled schedules",
        enabled_schedule_paths.len()
    );
    windmill_queue::tags::carry_lineage_over_rename(&old_id, &rw.new_id, &db).await?;
    let new_id = &rw.new_id;
    let repushed = async {
        for schedule_path in &enabled_schedule_paths {
            if let Some(schedule) = get_schedule_opt(&mut *tx, new_id, schedule_path).await? {
                tx = push_scheduled_job(&db, tx, &schedule, None, None).await?;
            }
        }
        Ok::<_, Error>(tx)
    }
    .await;
    if repushed.is_err() {
        windmill_queue::tags::invalidate_fork_parent_cache(new_id);
    }
    let mut tx = repushed?;

    // After every workspace_settings write above: fork cleanup locks a settings row before the
    // registry, so taking the registry first here would deadlock with it.
    migrate_fork_reservations(&mut tx, &old_id, &rw.new_id).await?;

    // Audit log in the same transaction as the workspace changes
    audit_log(
        &mut *tx,
        &authed,
        "workspace.change_workspace_id",
        ActionKind::Update,
        &rw.new_id,
        Some(&authed.email),
        Some(
            [("old_workspace_id", old_id.as_str())]
                .into_iter()
                .collect::<HashMap<&str, &str>>(),
        ),
    )
    .await?;

    tx.commit().await?;

    // Best-effort: the hooks stripped above still exist on GitHub pointing at
    // the old workspace URL; remove them (resources already live under the new id).
    #[cfg(all(feature = "enterprise", feature = "private"))]
    for (path, hook_id) in stale_webhooks {
        if let Ok(url) =
            windmill_common::git_sync_ee::resolve_repo_url_interpolated(&db, &rw.new_id, &path)
                .await
        {
            let _ =
                windmill_common::git_sync_ee::delete_repo_webhook(&db, &rw.new_id, &url, hook_id)
                    .await;
        }
    }

    // A rename changes which workspace each id denotes. Workspace ids are reclaimable, so the new
    // id may still carry a previous occupant's cached resolution, and the old id now names an
    // archived row. Drop both rather than reason about which cached answers are still true.
    windmill_queue::tags::invalidate_fork_parent_cache(&rw.new_id);
    windmill_queue::tags::invalidate_fork_parent_cache(&old_id);
    if let Err(e) = windmill_queue::tags::notify_fork_lineage_reset(&db).await {
        tracing::warn!("failed to broadcast fork lineage change: {e:#}");
    }

    // The children's parent_workspace_id changed (old root -> new root); invalidate their fork-parent
    // routing cache and their billing-workspace mapping so jobs route + meter under the renamed root
    // rather than the old (archived) one, instead of waiting for the caches' TTLs.
    for child in &reparented_children {
        windmill_queue::tags::invalidate_fork_parent_cache(child);
        windmill_common::workspaces::invalidate_fork_ancestor_chain_cache(child);
        // Grandchildren's cached chains contain the old (renamed-away) ancestor id; a stale
        // chain drops all defer ancestors in the ducklake resolver, and tag resolution walks to
        // the nearest servable ancestor, so a nested fork would be tagged for the old root and
        // nothing would serve it. Sweep the subtree rather than letting it wait out the TTL.
        for id in windmill_common::workspaces::list_fork_descendants(&db, child)
            .await
            .unwrap_or_default()
        {
            windmill_common::workspaces::invalidate_fork_ancestor_chain_cache(&id);
            windmill_queue::tags::invalidate_fork_parent_cache(&id);
        }
        #[cfg(feature = "cloud")]
        windmill_common::workspaces::invalidate_billing_workspace_cache(child);
    }

    // Archive old workspace: disable schedules, cancel remaining jobs, set deleted=true
    // Note: schedules were already moved to new workspace, so this will find 0 schedules
    info!("Archiving old workspace");
    let (_schedules_count, canceled_count, _deleted_tokens_count) =
        archive_workspace_impl(&db, &old_id, &authed, None).await?;

    // The old id stays live between the commit above and the archive, and a fork copy created for
    // it in that window registers under it. Creation checks the workspace is live under the fork
    // lock, so once this has run under it, no copy can be reserved for the old id any more.
    let mut tx = db.begin().await?;
    windmill_common::workspaces::lock_fork_datatables(&mut tx, &old_id).await?;
    migrate_fork_reservations(&mut tx, &old_id, &rw.new_id).await?;
    tx.commit().await?;

    info!(
        "Workspace id change completed: moved {} to {}, archived old workspace",
        old_id, rw.new_id
    );

    Ok(format!(
        "Moved workspace from {} to {}, archived old workspace (canceled {} remaining jobs)",
        &old_id, &rw.new_id, canceled_count
    ))
}

/// A fork copy reserved for the old id would otherwise be unreachable: its creator cannot import
/// into it or finish its fork under the new id, and nothing else would ever drop it.
async fn migrate_fork_reservations(
    tx: &mut Transaction<'_, Postgres>,
    old_id: &str,
    new_id: &str,
) -> Result<()> {
    const MIGRATE: &str = r#"UPDATE global_settings SET value = jsonb_set(value, '{databases}', (
               SELECT COALESCE(jsonb_object_agg(k, CASE WHEN v->>'workspace_id' = $1
                   THEN jsonb_set(v, '{workspace_id}', to_jsonb($2::text)) ELSE v END), '{}'::jsonb)
               FROM jsonb_each(COALESCE(value->'databases', '{}'::jsonb)) AS e(k, v)
           ))
           WHERE name = $3"#;
    sqlx::query(MIGRATE)
        .bind(old_id)
        .bind(new_id)
        .bind("custom_instance_pg_databases")
        .execute(&mut **tx)
        .await?;
    // External copies are registered in the cluster state, which its writers rewrite whole under
    // the lifecycle lock. Only taken when there is something to move, as setup can hold it for as
    // long as the cluster takes to answer.
    let state = windmill_common::global_settings::EXTERNAL_INSTANCE_PG_STATE_SETTING;
    let reserved = sqlx::query_scalar::<_, bool>(
        "SELECT EXISTS (SELECT 1 FROM global_settings, jsonb_each(value->'databases') AS e(k, v)
          WHERE name = $1 AND jsonb_typeof(value->'databases') = 'object'
            AND v->>'workspace_id' = $2)",
    )
    .bind(state)
    .bind(old_id)
    .fetch_one(&mut **tx)
    .await?;
    if reserved {
        windmill_common::external_instance_pg::lock_external_instance_pg_state(tx).await?;
        sqlx::query(MIGRATE)
            .bind(old_id)
            .bind(new_id)
            .bind(state)
            .execute(&mut **tx)
            .await?;
    }
    Ok(())
}

#[derive(Deserialize)]
pub(crate) struct DeleteWorkspaceQuery {
    pub(crate) only_delete_forks: Option<bool>,
}

/// How long the request waits for the deletion before answering that it continues without it.
/// Under the idle timeouts proxies commonly default to.
const DELETE_WORKSPACE_WAIT: std::time::Duration = std::time::Duration::from_secs(25);

/// Runs the deletion detached from the request: it takes time proportional to the workspace's
/// jobs, and a client or proxy giving up would otherwise roll it back, on every attempt alike.
pub(crate) async fn delete_workspace(
    Extension(db): Extension<DB>,
    Path(w_id): Path<String>,
    authed: ApiAuthed,
    Query(dwq): Query<DeleteWorkspaceQuery>,
) -> Result<String> {
    let origin = windmill_common::request_origin::current();
    let id = w_id.clone();
    // Tracked so a shutdown waits for it: one between the commit and the cleanup after it would
    // leave a fork's storage behind.
    let task = crate::workspaces::BACKGROUND_FORKS.track_future(async move {
        let run = delete_workspace_inner(&db, &w_id, authed, dwq);
        let result = match origin {
            Some(o) => windmill_common::request_origin::scope((*o).clone(), run).await,
            None => run.await,
        };
        // The request may be gone, and with it the only other place this is reported.
        if let Err(e) = &result {
            tracing::warn!("deleting workspace {w_id} failed: {e:#}");
        }
        result
    });
    let mut deletion = windmill_common::log_context::spawn_with_log_context(task);
    match tokio::time::timeout(DELETE_WORKSPACE_WAIT, &mut deletion).await {
        Ok(done) => {
            done.map_err(|e| Error::internal_err(format!("deleting workspace {id}: {e}")))?
        }
        Err(_) => Ok(format!(
            "Workspace {id} is large: its deletion continues in the background, and it stays \
             listed until that is done."
        )),
    }
}

async fn delete_workspace_inner(
    db: &DB,
    w_id: &str,
    authed: ApiAuthed,
    dwq: DeleteWorkspaceQuery,
) -> Result<String> {
    if w_id == "admins" {
        return Err(Error::BadRequest(
            "admins workspace cannot be deleted".to_string(),
        ));
    }

    let is_fork = workspace_is_fork(db, w_id).await?;
    if dwq.only_delete_forks.unwrap_or(false) && !is_fork {
        return Err(Error::BadRequest(
            "Cannot delete this workspace because it is not a workspace fork.".to_string(),
        ));
    }

    let mut tx = db.begin().await?;
    let as_workspace_admin = !(is_fork && is_workspace_owner(&authed, w_id, &mut tx).await?)
        && !windmill_api_auth::is_super_admin_authed(db, &authed).await?;
    if as_workspace_admin {
        // `only_delete_forks` is how the MCP `delete_fork` tool calls, with a token minted without
        // its caller's restrictions: it stays with the fork's owner.
        if !*CLOUD_HOSTED || dwq.only_delete_forks.unwrap_or(false) {
            return Err(Error::PermissionDenied(
                "Deleting this workspace requires being the fork's owner or a superadmin"
                    .to_string(),
            ));
        }
        require_cloud_self_serve_deletion(db, &authed, w_id).await?;
    }

    // Don't hard-delete a workspace that still has a dev workspace paired to it: the FK is
    // ON DELETE SET NULL, which would orphan the (prefix-less) dev into a parentless, non-fork row
    // its owner could no longer self-delete. Require detaching/deleting the dev first. Ordinary
    // forks have no such guard — they keep their prefix and stay owner-deletable when orphaned.
    // Archived devs (deleted = true) are included: they keep is_dev_workspace = true, so SET NULL on
    // their parent would violate the `is_dev ⇒ has parent` CHECK and fail the whole delete with a 500.
    if let Some(dev_id) = sqlx::query_scalar!(
        "SELECT id FROM workspace WHERE parent_workspace_id = $1 AND is_dev_workspace",
        w_id
    )
    .fetch_optional(&mut *tx)
    .await?
    {
        return Err(Error::BadRequest(format!(
            "Cannot delete workspace '{}' because it has a dev workspace ('{}'). Detach or delete the dev workspace first.",
            w_id, dev_id
        )));
    }

    // Deleting an attached dev workspace removes the parent prod's dev_workspace_lock (below), so it
    // must be a prod-admin action, not just the dev's own owner (dev ownership can diverge from
    // prod's) — mirrors detach_dev_workspace, which is prod-admin gated.
    require_prod_admin_for_dev_workspace(db, &authed, w_id).await?;

    // Snapshot the fork's ducklake namespaces + RESOLVE their connection material NOW — the
    // registry rows and the fork's `$res:` resources both CASCADE with the workspace row —
    // but the destructive cleanup itself runs only after the commit below: a delete that
    // fails mid-way must never leave a live workspace with its fork data destroyed and no
    // registry row to retry from. Read-only: nothing is dropped here.
    // Read before the delete: another workspace's data table entry can point at one of this
    // workspace's, or be a clone taking its roles from one, and deleting the workspace it names
    // leaves it resolving to nothing. Nothing sweeps them — turning them back into copies would
    // hand each fork the database outright — so the deleter is told which data tables they just
    // stranded.
    let stranded_pointers = sqlx::query_as::<_, (String, String)>(
        r#"SELECT ws.workspace_id, dt.key
           FROM workspace_settings ws
           CROSS JOIN LATERAL jsonb_each(COALESCE(ws.datatable->'datatables', '{}'::jsonb)) dt
           WHERE dt.value->'reference'->>'workspace_id' = $1
              OR dt.value->'governed_by'->>'workspace_id' = $1
           ORDER BY ws.workspace_id, dt.key"#,
    )
    .bind(w_id)
    .fetch_all(db)
    .await
    .unwrap_or_default();

    let fork_ducklake_cleanups = prepare_fork_ducklake_cleanups(db, w_id, None)
        .await
        .unwrap_or_else(|e| {
            tracing::warn!("deleting workspace {w_id}: preparing ducklake cleanup: {e:#}");
            vec![]
        });
    // A child fork reads through to this fork's prefix, or to the one this fork shares, and a
    // child sharing the storage writes into it: deleting this link would destroy the child's
    // data, or leave its chain without the isolating fork, writing the root's own keys. Under the
    // lock forking this workspace takes, so no child can commit between the check and the delete.
    // The pool's statement limit is sized for requests: one statement below covers all the
    // workspace's jobs, and this lock waits for a concurrent deletion doing the same.
    sqlx::query("SET LOCAL statement_timeout = '1h'")
        .execute(&mut *tx)
        .await?;
    windmill_common::workspaces::lock_fork_datatables(&mut tx, w_id).await?;
    let chain = windmill_common::workspaces::workspace_with_fork_ancestors(db, w_id).await?;
    let isolating_with_children = sqlx::query_scalar!(
        "SELECT EXISTS (SELECT 1 FROM fork_storage_namespace WHERE workspace_id = ANY($1))
            AND EXISTS (SELECT 1 FROM workspace WHERE parent_workspace_id = $2)",
        &chain,
        w_id
    )
    .fetch_one(&mut *tx)
    .await?
    .unwrap_or(false);
    if isolating_with_children {
        return Err(Error::BadRequest(format!(
            "the forks of {w_id} reach its fork chain's isolated object storage through it: \
             delete them first"
        )));
    }
    // Nothing can reach a deleted fork's prefix once it is gone, so it is always purged.
    let fork_storage_purges = prepare_fork_storage_purges(db, w_id, None)
        .await
        .unwrap_or_else(|e| {
            tracing::warn!("deleting workspace {w_id}: preparing storage purge: {e:#}");
            vec![]
        });

    // For the audit entry: nothing else says what the workspace was once its rows are gone.
    let details = sqlx::query_scalar::<_, sqlx::types::Json<HashMap<String, String>>>(
        "SELECT jsonb_strip_nulls(jsonb_build_object(
             'name', w.name, 'owner', w.owner, 'created_at', w.created_at::text,
             'archived', w.deleted::text, 'parent_workspace_id', w.parent_workspace_id,
             'premium', w.premium::text, 'plan', ws.plan, 'customer_id', ws.customer_id,
             'members', (SELECT count(*) FROM usr WHERE workspace_id = w.id)::text,
             'as_workspace_admin', $2::bool::text))
         FROM workspace w LEFT JOIN workspace_settings ws ON ws.workspace_id = w.id
         WHERE w.id = $1",
    )
    .bind(w_id)
    .bind(as_workspace_admin)
    .fetch_optional(&mut *tx)
    .await?
    // A concurrent deletion held the lock above and has committed since.
    .ok_or_else(|| Error::NotFound(format!("Workspace {w_id} not found")))?
    .0;

    delete_workspace_rows(&mut tx, w_id).await?;

    // If this workspace is itself a dev workspace, deleting it dissolves the pairing, so also drop
    // the parent prod's reserved dev_workspace_lock (mirrors detach_dev_workspace) — otherwise prod
    // stays locked against direct deploy/forking with no dev workspace left to make changes in.
    let dev_lock_parent: Option<String> = sqlx::query_scalar!(
        "SELECT parent_workspace_id FROM workspace WHERE id = $1 AND is_dev_workspace",
        w_id
    )
    .fetch_optional(&mut *tx)
    .await?
    .flatten();

    // Capture direct child forks before the delete: the FK is ON DELETE SET NULL, so they're about to
    // be orphaned (their billing root changes from this workspace's root to themselves). We drop their
    // cached mappings after commit alongside the deleted id itself.
    let orphaned_children: Vec<String> = sqlx::query_scalar!(
        "SELECT id FROM workspace WHERE parent_workspace_id = $1",
        w_id
    )
    .fetch_all(&mut *tx)
    .await?;

    sqlx::query(
        "INSERT INTO workspace_id_release (workspace_id, owner, parent_workspace_id)
         SELECT id, owner, parent_workspace_id FROM workspace WHERE id = $1
         ON CONFLICT (workspace_id) DO UPDATE SET owner = EXCLUDED.owner,
             parent_workspace_id = EXCLUDED.parent_workspace_id, released_at = now()",
    )
    .bind(w_id)
    .execute(&mut *tx)
    .await?;

    sqlx::query!("DELETE FROM workspace WHERE id = $1", w_id)
        .execute(&mut *tx)
        .await?;

    if let Some(ref parent) = dev_lock_parent {
        sqlx::query!(
            "DELETE FROM workspace_protection_rule WHERE workspace_id = $1 AND name = $2",
            parent,
            DEV_WORKSPACE_LOCK_RULE_NAME
        )
        .execute(&mut *tx)
        .await?;
    }

    // Record under the instance-level "admins" workspace: the workspace's own audit rows are
    // kept but only superadmins read them once it is gone (a later workspace with the same id
    // reads from its own creation on), so this is where its deletion is found.
    audit_log(
        &mut *tx,
        &authed,
        "workspaces.delete",
        ActionKind::Delete,
        "admins",
        Some(w_id),
        Some(
            details
                .iter()
                .map(|(k, v)| (k.as_str(), v.as_str()))
                .collect(),
        ),
    )
    .await?;
    // The id is free once this commits, and a workspace created under it next must not inherit
    // what callers were resolved to here: every server drops those identities. A rename does not
    // free the old id, which stays archived until deleted here.
    sqlx::query!(
        "INSERT INTO notify_event (channel, payload) VALUES ('notify_workspace_auth_reset', $1)",
        w_id
    )
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    windmill_api_auth::auth::invalidate_workspace_from_cache(w_id);

    // Physical ducklake-namespace cleanup, post-commit, from the pre-read snapshot: fork
    // namespaces are deterministic from (id, lake), so an orphan would silently REATTACH to a
    // recreated identical fork id. Runs inline so every delete path is covered (CLI,
    // force-delete dialog, direct API — not just the sidebar flow, which still calls the
    // endpoint first for per-lake error toasts; the rerun is an idempotent no-op). Best
    // effort: failures are logged — the workspace row is already gone, and broken storage
    // credentials must not have made it undeletable.
    for e in cleanup_fork_ducklake_namespaces(db, w_id, fork_ducklake_cleanups).await {
        tracing::warn!(
            "deleted workspace {w_id}: ducklake namespace cleanup: {}",
            e.msg
        );
    }
    match purge_fork_storages_unless_live(db, w_id, fork_storage_purges).await {
        Ok(errors) => {
            for e in errors {
                tracing::warn!("deleted workspace {w_id}: storage purge: {e}");
            }
        }
        Err(e) => tracing::warn!("deleted workspace {w_id}: storage purge: {e:#}"),
    }

    if let Some(parent) = dev_lock_parent {
        windmill_common::workspaces::invalidate_protection_rules_cache(&parent);
    }

    // Workspace ids are reusable after permanent deletion, so drop every cached mapping keyed by the
    // deleted id (and any just-orphaned children) — otherwise a recreated id could inherit the gone
    // workspace's state within the caches' lifetimes. This covers fork->parent (tag routing) and
    // fork->root (billing), plus the premium/team-plan status: TEAM_PLAN_CACHE has no TTL and is only
    // evicted by the premium-change NOTIFY, so without this a reused id would keep the old workspace's
    // premium indefinitely (free forks/usage). Deeper (grandchild) descendants self-heal via the 60s
    // billing TTL.
    for id in std::iter::once(w_id).chain(orphaned_children.iter().map(String::as_str)) {
        windmill_queue::tags::invalidate_fork_parent_cache(id);
        windmill_common::workspaces::invalidate_fork_ancestor_chain_cache(id);
        #[cfg(feature = "cloud")]
        {
            windmill_common::workspaces::invalidate_billing_workspace_cache(id);
            windmill_common::workspaces::invalidate_team_plan_cache(id);
        }
    }
    // Deeper descendants' cached ancestor CHAINS still contain the deleted workspace: a stale
    // chain makes the ducklake resolver drop all defer ancestors (all-or-nothing on broken
    // links), and tag resolution walks to the nearest servable ancestor, so a nested fork would
    // keep a tag naming the deleted workspace that nothing serves. Anchor at the orphaned
    // children: the deleted row is gone, but their subtrees are intact.
    for child in orphaned_children.iter() {
        windmill_queue::tags::invalidate_fork_parent_cache(child);
        for id in windmill_common::workspaces::list_fork_descendants(db, child)
            .await
            .unwrap_or_default()
        {
            windmill_common::workspaces::invalidate_fork_ancestor_chain_cache(&id);
            windmill_queue::tags::invalidate_fork_parent_cache(&id);
        }
    }
    // The id is reclaimable, so its cached mapping must not outlive it anywhere: it can be claimed
    // again under a different parent well inside the TTL. That is a one-entry drop, cheap enough for
    // the ephemeral fork churn this endpoint sees. Orphaning descendants reshapes the tree instead,
    // which no single id identifies.
    let broadcast = if orphaned_children.is_empty() {
        windmill_queue::tags::notify_fork_lineage_change(db, w_id).await
    } else {
        windmill_queue::tags::notify_fork_lineage_reset(db).await
    };
    if let Err(e) = broadcast {
        tracing::warn!("failed to broadcast fork lineage change: {e:#}");
    }

    if stranded_pointers.is_empty() {
        Ok(format!("Deleted workspace {}", w_id))
    } else {
        let stranded = stranded_pointers
            .iter()
            .map(|(workspace_id, datatable)| format!("{workspace_id}/{datatable}"))
            .collect::<Vec<_>>()
            .join(", ");
        tracing::warn!("deleted workspace {w_id}: data tables left unresolved: {stranded}");
        Ok(format!(
            concat!(
                "Deleted workspace {}. These data tables were governed by it and no longer ",
                "resolve: {}. Their databases still exist; a superadmin can point them at ",
                "another workspace's data table."
            ),
            w_id, stranded
        ))
    }
}

#[derive(Deserialize)]
pub struct DropForkedDatatableDatabasesRequest {
    datatable_names: Vec<String>,
}

/// Drop forked datatable databases. Returns errors per datatable that failed.
/// Requires being the fork's owner or a super admin.
pub async fn drop_forked_datatable_databases(
    authed: ApiAuthed,
    Extension(user_db): Extension<UserDB>,
    Extension(db): Extension<DB>,
    Path(w_id): Path<String>,
    Json(req): Json<DropForkedDatatableDatabasesRequest>,
) -> Result<Json<Vec<String>>> {
    let is_fork = workspace_is_fork(&db, &w_id).await?;
    let mut tx = db.begin().await?;
    if !(is_fork && is_workspace_owner(&authed, &w_id, &mut tx).await?)
        && !windmill_api_auth::is_super_admin_authed(&db, &authed).await?
    {
        return Err(Error::PermissionDenied(
            "Dropping forked datatable databases requires being the fork's owner or a superadmin"
                .to_string(),
        ));
    }
    tx.commit().await?;

    let parent_w_id = sqlx::query_scalar!(
        "SELECT parent_workspace_id FROM workspace WHERE id = $1",
        &w_id
    )
    .fetch_optional(&db)
    .await?
    .flatten()
    .ok_or_else(|| Error::BadRequest("No parent workspace found".to_string()))?;

    let datatable_config = sqlx::query_scalar!(
        "SELECT datatable->'datatables' FROM workspace_settings WHERE workspace_id = $1",
        &w_id
    )
    .fetch_optional(&db)
    .await?
    .flatten()
    .unwrap_or(serde_json::json!({}));

    let datatables: HashMap<String, DataTable> =
        serde_json::from_value(datatable_config).unwrap_or_default();

    let mut errors: Vec<String> = Vec::new();
    // Data tables cloned from one database share its copy, which is dropped once for all of them.
    // Keyed by where the database lives too: copies on other clusters or servers can share a name.
    let mut dropped_dbs: HashSet<(String, Option<u16>, String)> = HashSet::new();
    // Only a clone is droppable, and a clone is terminal by construction: a kept data table is a
    // pointer at the parent's database, which this fork does not own.
    let cloned_database = |name: &str| {
        datatables
            .get(name)
            .filter(|dt| dt.forked_from.is_some())
            .and_then(|dt| dt.database.as_ref())
    };

    for dt_name in &req.datatable_names {
        let Some(database) = cloned_database(dt_name) else {
            continue;
        };

        if database.resource_type.is_windmill_managed() {
            let db_to_drop = &database.resource_path;
            let cluster = database.resource_type.as_ref().to_string();
            if !dropped_dbs.insert((cluster, None, db_to_drop.clone())) {
                continue;
            }
            let sharing: Vec<String> = req
                .datatable_names
                .iter()
                .filter(|name| {
                    cloned_database(name).is_some_and(|d| {
                        d.resource_type == database.resource_type && &d.resource_path == db_to_drop
                    })
                })
                .cloned()
                .collect();
            if !db_to_drop.starts_with("wm_fork_") {
                errors.push(format!(
                    "Refusing to drop instance database '{}' for datatable://{}:  name does not start with 'wm_fork_'",
                    db_to_drop, dt_name
                ));
                continue;
            }
            // The fork's own entry is what is going away; anything else still reaching the copy,
            // a child fork's pointer at this entry included, keeps it. The lock keeps a child fork
            // from gaining such a pointer before the drop.
            // A task of its own, so a client going away cannot stop it between dropping the
            // database and committing the entry's removal.
            let dropped = tokio::spawn({
                let (db, w_id, sharing, db_to_drop) =
                    (db.clone(), w_id.clone(), sharing.clone(), db_to_drop.clone());
                let resource_type = database.resource_type;
                async move {
                    let mut tx = db.begin().await?;
                    // The three locks a settings save takes, in its order: this workspace's data
                    // tables, its settings row, and the database itself. Without them a save could
                    // rename this entry, or point another one here, either side of the check below.
                    windmill_common::workspaces::lock_fork_datatables(&mut tx, &w_id).await?;
                    // The snapshot above was read unlocked: a save committing since could have
                    // repointed these entries, and they are removed below whatever they name by then.
                    for dt_name in &sharing {
                        let current = sqlx::query_scalar::<_, Option<serde_json::Value>>(
                            "SELECT datatable->'datatables'->$2 FROM workspace_settings
                         WHERE workspace_id = $1 FOR UPDATE",
                        )
                        .bind(&w_id)
                        .bind(dt_name)
                        .fetch_optional(&mut *tx)
                        .await?
                        .flatten()
                        .and_then(|v| serde_json::from_value::<DataTable>(v).ok());
                        if !current.is_some_and(|dt| {
                            dt.forked_from.is_some()
                                && dt.database.is_some_and(|d| {
                                    d.resource_type == resource_type
                                        && d.resource_path == db_to_drop
                                })
                        }) {
                            return Err(Error::BadRequest(format!(
                                "data table '{dt_name}' changed while it was being cleaned up"
                            )));
                        }
                    }
                    let external = resource_type
                        == windmill_common::workspaces::DataTableCatalogResourceType::ExternalInstance;
                    if external {
                        // Before the governance lock, in the order settings saves and fork
                        // finalization take the two.
                        windmill_common::external_instance_pg::lock_external_instance_pg_state(
                            &mut tx,
                        )
                        .await?;
                    }
                    windmill_common::datatable_roles::lock_instance_databases_governance(
                        &mut tx,
                        [db_to_drop.as_str()],
                    )
                    .await?;
                    // Before the entry is removed: child fork pointers are found through it.
                    let names: Vec<&str> = sharing.iter().map(String::as_str).collect();
                    let uses = windmill_common::workspaces::managed_database_uses_except(
                        &mut tx,
                        resource_type,
                        &db_to_drop,
                        &w_id,
                        &names,
                    )
                    .await?;
                    if !uses.is_empty() {
                        return Err(Error::BadRequest(format!(
                            "it is still used by {}",
                            uses.join(", ")
                        )));
                    }
                    // The entry goes with the database: a fork this one is cloned into afterwards
                    // must not inherit a pointer at a data table whose database is gone.
                    for dt_name in &sharing {
                        sqlx::query(
                            "UPDATE workspace_settings SET datatable = datatable #- ARRAY['datatables', $2]
                             WHERE workspace_id = $1",
                        )
                        .bind(&w_id)
                        .bind(dt_name)
                        .execute(&mut *tx)
                        .await?;
                    }
                    if external {
                        // Checks the uses of the database itself, and unregisters it.
                        windmill_common::external_instance_pg::drop_external_instance_database_unchecked(
                            &mut tx,
                            &db_to_drop,
                            sharing.first().map(|name| (w_id.as_str(), name.as_str())),
                        )
                        .await?;
                    } else {
                        windmill_common::drop_custom_instance_database_keep_entry(&db, &db_to_drop)
                            .await?;
                        sqlx::query(
                            "UPDATE global_settings SET value = value #- ARRAY['databases', $1]
                             WHERE name = 'custom_instance_pg_databases'",
                        )
                        .bind(&db_to_drop)
                        .execute(&mut *tx)
                        .await?;
                    }
                    tx.commit().await?;
                    Ok::<_, Error>(())
                }
            })
            .await
            .unwrap_or_else(|e| Err(Error::internal_err(format!("cleanup task failed: {e}"))));
            if let Err(e) = dropped {
                errors.push(format!(
                    "Could not drop instance database '{}' for datatable://{}: {}",
                    db_to_drop,
                    sharing.join(", datatable://"),
                    e
                ));
            }
        } else {
            // Clones on one resource share its copy, which stays while any of them is kept. Only
            // clones: a kept entry naming the resource cannot be put in the request.
            let mut kept: Vec<&String> = datatables
                .iter()
                .filter(|(name, dt)| {
                    !req.datatable_names.contains(name)
                        && dt.forked_from.is_some()
                        && dt.database.as_ref().is_some_and(|d| {
                            d.resource_type == database.resource_type
                                && d.resource_path == database.resource_path
                        })
                })
                .map(|(name, _)| name)
                .collect();
            if !kept.is_empty() {
                kept.sort();
                errors.push(format!(
                    "Could not drop the database of datatable://{dt_name}: it is still used by data \
                     tables {}",
                    kept.iter()
                        .map(|name| format!("'{name}'"))
                        .collect::<Vec<_>>()
                        .join(", ")
                ));
                continue;
            }
            let fork_pg = match crate::workspaces::resolve_pg_source_checked(
                &db,
                &user_db,
                &authed,
                &w_id,
                &format!("datatable://{}", dt_name),
            )
            .await
            {
                Ok(pg) => pg,
                Err(e) => {
                    errors.push(format!(
                        "Could not resolve fork resource for datatable://{}: {}",
                        dt_name, e
                    ));
                    continue;
                }
            };
            // We cannot drop the current database, so we connect to the parent's version to run DROP DATABASE on
            // the forked version
            let parent_pg = match crate::workspaces::resolve_pg_source_checked(
                &db,
                &user_db,
                &authed,
                &parent_w_id,
                &format!("datatable://{}", dt_name),
            )
            .await
            {
                Ok(pg) => pg,
                Err(e) => {
                    errors.push(format!(
                        "Could not resolve parent resource for datatable://{}: {}",
                        dt_name, e
                    ));
                    continue;
                }
            };

            let db_to_drop = &fork_pg.dbname;
            if let Err(e) = windmill_common::validate_dbname(db_to_drop) {
                errors.push(format!(
                    "Invalid database name '{}' for datatable://{}: {}",
                    db_to_drop, dt_name, e
                ));
                continue;
            }
            if !db_to_drop.starts_with("wm_fork_") {
                errors.push(format!(
                    "Refusing to drop resource database '{}' for datatable://{}: name does not start with 'wm_fork_'",
                    db_to_drop, dt_name
                ));
                continue;
            }
            if !dropped_dbs.insert((parent_pg.host.clone(), parent_pg.port, db_to_drop.clone())) {
                continue;
            }

            match parent_pg.connect(Some(&db)).await {
                Ok((client, connection)) => {
                    let join_handle = tokio::spawn(async move { connection.await });
                    if let Err(e) = drop_database_with_sessions(&client, db_to_drop).await {
                        errors.push(format!(
                            "Could not drop database '{}' for datatable://{}: {}",
                            db_to_drop,
                            dt_name,
                            windmill_common::error::pg_error_message(&e)
                        ));
                    }
                    drop(client);
                    let _ = windmill_common::shutdown_pg_connection(join_handle).await;
                }
                Err(e) => {
                    errors.push(format!(
                        "Could not connect to drop database for datatable://{}: {}",
                        dt_name, e
                    ));
                }
            }
        }
    }

    Ok(Json(errors))
}

/// Drops `dbname`, whose name the caller validated, along with the sessions still connected to
/// it: a worker keeps an idle connection to a database it ran a job on, and a plain
/// `DROP DATABASE` fails for as long as one exists.
async fn drop_database_with_sessions(
    client: &tokio_postgres::Client,
    dbname: &str,
) -> std::result::Result<(), tokio_postgres::Error> {
    let version = client
        .query_typed_one("SELECT current_setting('server_version_num')::int", &[])
        .await?
        .get::<_, i32>(0);
    if version >= 130000 {
        client
            .execute_typed(&format!("DROP DATABASE \"{dbname}\" WITH (FORCE)"), &[])
            .await?;
        return Ok(());
    }
    // No `FORCE` before 13. The drop below waits a few seconds for the sessions to exit, and
    // reports the ones this role was not allowed to terminate.
    if let Err(e) = client
        .execute_typed(
            "SELECT pg_terminate_backend(pid) FROM pg_stat_activity
             WHERE datname = $1 AND pid <> pg_backend_pid()",
            &[typed(&dbname)],
        )
        .await
    {
        tracing::warn!(
            "Failed to terminate connections to '{dbname}': {}",
            windmill_common::error::pg_error_message(&e)
        );
    }
    client
        .execute_typed(&format!("DROP DATABASE \"{dbname}\""), &[])
        .await?;
    Ok(())
}

/// Drop this fork workspace's ducklake namespaces: the `wm_fork_*` metadata schema in each
/// lake's catalog database, plus (best effort) the fork's `__wm_forks/<wid>/…` data files in
/// the workspace storage. Driven by the `fork_ducklake_namespace` registry written at first
/// fork attach, so it works even after settings drift. Returns errors per lake that failed;
/// the registry row is only deleted once both cleanups succeeded, so a retry resumes.
/// Requires being the fork's owner or a super admin. `delete_workspace` also
/// runs this inline (the UI calls this endpoint first for error visibility; the inline run
/// covers every other delete path — CLI, force-delete dialogs, direct API — whose row delete
/// would otherwise CASCADE the registry away while orphaning the physical namespaces, which a
/// recreated identical fork id would then silently reattach).
pub async fn drop_forked_ducklake_namespaces(
    authed: ApiAuthed,
    Extension(db): Extension<DB>,
    Path(w_id): Path<String>,
) -> Result<Json<Vec<String>>> {
    let is_fork = workspace_is_fork(&db, &w_id).await?;
    let mut tx = db.begin().await?;
    if !(is_fork && is_workspace_owner(&authed, &w_id, &mut tx).await?)
        && !windmill_api_auth::is_super_admin_authed(&db, &authed).await?
    {
        return Err(Error::PermissionDenied(
            "Dropping forked ducklake namespaces requires being the fork's owner or a superadmin"
                .to_string(),
        ));
    }
    tx.commit().await?;
    require_prod_admin_for_dev_workspace(&db, &authed, &w_id).await?;
    Ok(Json(
        drop_forked_ducklake_namespaces_impl(&db, &w_id, None)
            .await?
            .into_iter()
            .map(|i| i.msg)
            .collect(),
    ))
}

/// The cleanup itself, shared by the endpoint and the post-commit `delete_workspace` run. No
/// authorization of its own — callers gate.
pub(crate) async fn drop_forked_ducklake_namespaces_impl(
    db: &DB,
    w_id: &str,
    res_fallback_w_id: Option<&str>,
) -> Result<Vec<ForkDucklakeCleanupIssue>> {
    let prepared = prepare_fork_ducklake_cleanups(db, w_id, res_fallback_w_id).await?;
    Ok(cleanup_fork_ducklake_namespaces(db, w_id, prepared).await)
}

struct ForkDucklakeNamespaceRow {
    ducklake_name: String,
    metadata_schema: String,
    catalog: String,
    storage: String,
    storage_ref: String,
    schema_dropped: bool,
    data_path: String,
}

/// A namespace row plus its RESOLVED connection material. `delete_workspace` prepares these
/// BEFORE its transaction commits — the registry rows AND the fork's `$res:` resources both
/// disappear with the workspace row — and runs the destructive cleanup only AFTER the commit:
/// a delete that fails mid-way must never leave a live workspace with its fork data
/// destroyed, and a committed delete must still be able to reach catalogs/storages whose
/// credentials lived in the (now gone) fork resources. Per-row resolution failures are
/// carried as strings so they surface with the other cleanup errors.
pub(crate) struct PreparedForkDucklakeCleanup {
    ns: ForkDucklakeNamespaceRow,
    catalog_pg: std::result::Result<windmill_common::PgDatabase, String>,
    store: std::result::Result<(windmill_types::s3::LargeFileStorage, serde_json::Value), String>,
}

/// One row per (lake, catalog, storage, data path) ever attached — settings drift adds rows,
/// so every location the fork wrote gets cleaned, not just the first. Read-only: resolves
/// credentials but destroys nothing.
/// `res_fallback_w_id`: second workspace to resolve `$res:` catalog/storage paths against
/// when the row's own workspace no longer has them — the retry path runs AFTER the fork and
/// its resources were deleted. Fork resources are clones of a parent's, so the workspace
/// being forked again is the natural donor. None on live-workspace paths.
pub(crate) async fn prepare_fork_ducklake_cleanups(
    db: &DB,
    w_id: &str,
    res_fallback_w_id: Option<&str>,
) -> Result<Vec<PreparedForkDucklakeCleanup>> {
    let rows = sqlx::query_as!(
        ForkDucklakeNamespaceRow,
        r#"SELECT ducklake_name AS "ducklake_name!", metadata_schema AS "metadata_schema!",
                  catalog AS "catalog!", storage AS "storage!",
                  storage_ref AS "storage_ref!", data_path AS "data_path!",
                  schema_dropped AS "schema_dropped!"
             FROM fork_ducklake_namespace WHERE workspace_id = $1"#,
        w_id
    )
    .fetch_all(db)
    .await?;
    let mut prepared = Vec::with_capacity(rows.len());
    for ns in rows {
        let catalog_pg = if ns.schema_dropped {
            // Schema phase already done — the retry needs no catalog connection at all
            // (its credentials may be unresolvable for good with the fork's resources gone).
            Err("unused: metadata schema already dropped".to_string())
        } else {
            resolve_fork_catalog_pg(db, w_id, res_fallback_w_id, &ns.ducklake_name, &ns.catalog)
                .await
                .map_err(|e| e.to_string())
        };
        let storage = Some(ns.storage.as_str()).filter(|s| !s.is_empty());
        let store = resolve_fork_storage(db, w_id, res_fallback_w_id, storage, &ns.storage_ref)
            .await
            .map_err(|e| e.to_string());
        prepared.push(PreparedForkDucklakeCleanup { ns, catalog_pg, store });
    }
    Ok(prepared)
}

/// Drop the prepared namespaces' metadata schemas + data files, deleting each registry row
/// only after both succeed (a no-op when the row already cascaded away with the workspace).
/// Returns per-namespace error strings; never fails as a whole.
/// One failed step of a fork ducklake cleanup. `blocking` = the metadata schema (or its
/// guards) failed, so the namespace is still attachable and a same-id fork must NOT be
/// created. Non-blocking = the schema is gone and only data files (or the registry-row
/// delete) failed — inert storage leftovers, tracked by the surviving row and swept by the
/// next successful cleanup of the same prefix.
pub(crate) struct ForkDucklakeCleanupIssue {
    pub(crate) blocking: bool,
    pub(crate) msg: String,
}

pub(crate) async fn cleanup_fork_ducklake_namespaces(
    db: &DB,
    w_id: &str,
    prepared: Vec<PreparedForkDucklakeCleanup>,
) -> Vec<ForkDucklakeCleanupIssue> {
    // The registration once-cache must not outlive the rows it mirrors: a same-id fork
    // recreated within the TTL would otherwise skip re-registration, and ITS eventual
    // deletion would find no rows — orphaning the deterministic namespace for the next
    // same-id fork to silently reattach.
    windmill_common::workspaces::invalidate_fork_ducklake_registration_cache(w_id);
    let mut errors: Vec<ForkDucklakeCleanupIssue> = Vec::new();
    for PreparedForkDucklakeCleanup { ns, catalog_pg, store } in prepared {
        // Hard guards mirroring the forked-datatable drop: never touch a schema outside the
        // fork prefix, never delete outside the fork data dir — even if a registry row was
        // somehow tampered with.
        if !ns
            .metadata_schema
            .starts_with(windmill_common::workspaces::FORK_DUCKLAKE_SCHEMA_PREFIX)
        {
            errors.push(ForkDucklakeCleanupIssue {
                blocking: true,
                msg: format!(
                    "Refusing to drop schema '{}' for ducklake://{}: name does not start with '{}'",
                    ns.metadata_schema,
                    ns.ducklake_name,
                    windmill_common::workspaces::FORK_DUCKLAKE_SCHEMA_PREFIX
                ),
            });
            continue;
        }
        // The fork's directory segment, NOT the raw workspace id: ids are only
        // git-branch-safe and may contain `/`, which raw would let one fork's prefix nest
        // inside a sibling's (`wm-fork-a/b` under `wm-fork-a`) and be swept by its cleanup.
        let expected_prefix = format!(
            "{}/{}/",
            windmill_common::workspaces::FORK_DUCKLAKE_DATA_DIR,
            windmill_common::workspaces::fork_data_dir_segment(w_id)
        );
        if !format!("{}/", ns.data_path.trim_end_matches('/')).starts_with(&expected_prefix) {
            errors.push(ForkDucklakeCleanupIssue {
                blocking: true,
                msg: format!(
                    "Refusing to delete data path '{}' for ducklake://{}: not under '{}'",
                    ns.data_path, ns.ducklake_name, expected_prefix
                ),
            });
            continue;
        }

        let drop_res = if ns.schema_dropped {
            // Recorded as already dropped by a prior partial cleanup; skipping means no
            // catalog credentials are needed. Registration resets the flag when a live fork
            // re-attaches (recreating the schema).
            Ok(())
        } else {
            match catalog_pg {
                Ok(pg) => drop_fork_ducklake_metadata_schema(db, pg, &ns.metadata_schema).await,
                Err(e) => Err(Error::internal_err(e)),
            }
        };
        if let Err(e) = drop_res {
            errors.push(ForkDucklakeCleanupIssue {
                blocking: true,
                msg: format!(
                    "Could not drop metadata schema '{}' for ducklake://{}: {e}",
                    ns.metadata_schema, ns.ducklake_name
                ),
            });
            continue;
        }
        let delete_res = match store {
            Ok((lfs, resource_value)) => {
                delete_fork_ducklake_data(lfs, resource_value, &ns.data_path).await
            }
            Err(e) => Err(Error::internal_err(e)),
        };
        if let Err(e) = delete_res {
            // Record the completed schema phase so retries never need catalog credentials
            // again (best effort — a failed update just means the next retry re-drops an
            // absent schema, which requires the catalog to be reachable).
            sqlx::query!(
                "UPDATE fork_ducklake_namespace SET schema_dropped = true
                 WHERE workspace_id = $1 AND ducklake_name = $2 AND catalog = $3
                   AND storage = $4 AND storage_ref = $5 AND data_path = $6",
                w_id,
                &ns.ducklake_name,
                &ns.catalog,
                &ns.storage,
                &ns.storage_ref,
                &ns.data_path,
            )
            .execute(db)
            .await
            .ok();
            errors.push(ForkDucklakeCleanupIssue {
                blocking: false,
                msg: format!(
                    "Dropped metadata schema but could not delete data files under '{}' for ducklake://{}: {e}",
                    ns.data_path, ns.ducklake_name
                ),
            });
            continue;
        }
        sqlx::query!(
            "DELETE FROM fork_ducklake_namespace
             WHERE workspace_id = $1 AND ducklake_name = $2 AND catalog = $3
               AND storage = $4 AND storage_ref = $5 AND data_path = $6",
            w_id,
            &ns.ducklake_name,
            &ns.catalog,
            &ns.storage,
            &ns.storage_ref,
            &ns.data_path,
        )
        .execute(db)
        .await
        .map_err(|e| {
            errors.push(ForkDucklakeCleanupIssue {
                blocking: false,
                msg: format!(
                    "Cleaned ducklake://{} but could not delete its registry row: {e}",
                    ns.ducklake_name
                ),
            })
        })
        .ok();
    }
    errors
}

/// Drop the fork's metadata schema in the catalog database recorded by the registry row —
/// NOT whatever the fork's settings point at by now: a drifted catalog resource must not make
/// cleanup drop a schema in the wrong database while orphaning the real one. The pg schema
/// holds only DuckLake metadata tables (auto-created at first fork attach), so a plain
/// `DROP SCHEMA … CASCADE` on the catalog connection removes the whole fork namespace.
/// Resolve the catalog connection recorded in the registry row (read-only): instance
/// identities rebuild instance creds; resource identities resolve their `$res:` in the fork's
/// workspace — which is why this must run BEFORE the workspace (and its resources) are
/// deleted. Mysql never registers (rejected at resolution).
async fn resolve_fork_catalog_pg(
    db: &DB,
    w_id: &str,
    res_fallback_w_id: Option<&str>,
    ducklake_name: &str,
    catalog: &str,
) -> Result<windmill_common::PgDatabase> {
    let (resource_type, resource_path) = catalog.split_once(':').ok_or_else(|| {
        Error::internal_err(format!(
            "ducklake://{ducklake_name}: malformed registry catalog identity `{catalog}`"
        ))
    })?;
    let catalog_resource = if resource_type == "external_instance" {
        serde_json::to_value(
            windmill_common::external_instance_pg::external_instance_connection_unchecked(
                db,
                resource_path,
                false,
            )
            .await?,
        )
        .map_err(|e| Error::internal_err(format!("serializing pg creds: {e}")))?
    } else if resource_type == "instance" {
        let mut pg_creds = windmill_common::PgDatabase::parse_uri(
            &windmill_common::get_database_url().await?.as_str().await,
        )?;
        pg_creds.dbname = resource_path.to_string();
        pg_creds.user = Some("custom_instance_user".to_string());
        pg_creds.password =
            Some(windmill_common::utils::get_custom_pg_instance_password(db).await?);
        serde_json::to_value(&pg_creds)
            .map_err(|e| Error::internal_err(format!("serializing pg creds: {e}")))?
    } else {
        resolve_res_with_fallback(db, w_id, res_fallback_w_id, resource_path).await?
    };
    serde_json::from_value(catalog_resource).map_err(|e| {
        Error::internal_err(format!(
            "ducklake://{ducklake_name}: catalog resource is not a postgres database: {e}"
        ))
    })
}

async fn drop_fork_ducklake_metadata_schema(
    db: &DB,
    pg: windmill_common::PgDatabase,
    metadata_schema: &str,
) -> Result<()> {
    let (client, connection) = pg.connect(Some(db)).await?;
    let join_handle = tokio::spawn(async move { connection.await });
    let res = client
        .execute_typed(
            &format!(
                "DROP SCHEMA IF EXISTS \"{}\" CASCADE",
                metadata_schema.replace('"', "\"\"")
            ),
            &[],
        )
        .await;
    drop(client);
    let _ = windmill_common::shutdown_pg_connection(join_handle).await;
    res.map_err(|e| Error::internal_err(format!("{e:#}")))?;
    Ok(())
}

/// Resolve the storage identified by the registry's `storage_ref` (read-only) — the storage
/// that was active when the fork's data was WRITTEN, not whatever the logical storage name
/// points at by deletion time (a repointed storage must not orphan the original fork data,
/// nor get a colliding prefix deleted). `storage_ref` = '' falls back to resolving the
/// logical name against current settings (registration couldn't identify the storage — best
/// effort). Resolves the `$res:` in the fork's workspace, which is why this must run BEFORE
/// the workspace is deleted.
async fn resolve_fork_storage(
    db: &DB,
    w_id: &str,
    res_fallback_w_id: Option<&str>,
    storage: Option<&str>,
    storage_ref: &str,
) -> Result<(windmill_types::s3::LargeFileStorage, serde_json::Value)> {
    use windmill_types::s3::{
        AzureBlobStorage, FilesystemStorage, GoogleCloudStorage, LargeFileStorage, S3Storage,
    };

    let lfs: LargeFileStorage = if let Some((typ, path)) = storage_ref.split_once(':') {
        // Rebuild the LFS entry from the registered identity; only the variant (which
        // resource parser applies) and the path matter to `lfs_to_object_store_resource`.
        let s3 = |p: &str| S3Storage {
            s3_resource_path: p.to_string(),
            public_resource: None,
            advanced_permissions: None,
        };
        match typ {
            "S3Storage" => LargeFileStorage::S3Storage(s3(path)),
            "S3AwsOidc" => LargeFileStorage::S3AwsOidc(s3(path)),
            "AzureBlobStorage" => LargeFileStorage::AzureBlobStorage(AzureBlobStorage {
                azure_blob_resource_path: path.to_string(),
                public_resource: None,
                advanced_permissions: None,
            }),
            "AzureWorkloadIdentity" => LargeFileStorage::AzureWorkloadIdentity(AzureBlobStorage {
                azure_blob_resource_path: path.to_string(),
                public_resource: None,
                advanced_permissions: None,
            }),
            "GoogleCloudStorage" => LargeFileStorage::GoogleCloudStorage(GoogleCloudStorage {
                gcs_resource_path: path.to_string(),
                public_resource: None,
                advanced_permissions: None,
            }),
            "FilesystemStorage" => LargeFileStorage::FilesystemStorage(FilesystemStorage {
                root_path: path.to_string(),
                public_resource: None,
                advanced_permissions: None,
            }),
            other => {
                return Err(Error::internal_err(format!(
                    "unknown registered storage type `{other}`"
                )))
            }
        }
    } else {
        let lfs_json = sqlx::query_scalar!(
            "SELECT large_file_storage FROM workspace_settings WHERE workspace_id = $1",
            w_id
        )
        .fetch_optional(db)
        .await?
        .flatten()
        .ok_or_else(|| Error::BadRequest("workspace has no storage configured".to_string()))?;
        // Named storages live under `secondary_storage`; `None`/`_default_` is the primary.
        match storage.filter(|s| *s != "_default_") {
            None => serde_json::from_value(lfs_json.clone())
                .map_err(|e| Error::internal_err(format!("parsing large_file_storage: {e}")))?,
            Some(name) => serde_json::from_value(
                lfs_json
                    .get("secondary_storage")
                    .and_then(|s| s.get(name))
                    .cloned()
                    .ok_or_else(|| {
                        Error::BadRequest(format!("workspace has no storage named {name}"))
                    })?,
            )
            .map_err(|e| Error::internal_err(format!("parsing storage {name}: {e}")))?,
        }
    };
    // Filesystem storage stores a direct path (`lfs_to_object_store_resource` ignores the
    // resource value); everything else references a resource whose stored path may or may not
    // carry the `$res:` prefix — same normalization as `get_workspace_s3_resource_from_lfs`.
    let resource_value = if matches!(lfs, LargeFileStorage::FilesystemStorage(_)) {
        serde_json::Value::Null
    } else {
        let path = lfs.get_s3_resource_path();
        let path = path.strip_prefix("$res:").unwrap_or(path);
        resolve_res_with_fallback(db, w_id, res_fallback_w_id, path).await?
    };
    Ok((lfs, resource_value))
}

/// Resolve a `$res:` path in `w_id`, falling back to the same path in `res_fallback_w_id`
/// when the first lookup fails — retry-path cleanups run after the fork workspace (and its
/// cloned resource rows) were deleted, and the fork's resources were clones of a parent's.
async fn resolve_res_with_fallback(
    db: &DB,
    w_id: &str,
    res_fallback_w_id: Option<&str>,
    resource_path: &str,
) -> Result<serde_json::Value> {
    let res = windmill_common::workspaces::transform_json_value_unchecked(
        &serde_json::Value::String(format!("$res:{resource_path}")),
        w_id,
        db,
    )
    .await;
    match (res, res_fallback_w_id) {
        (Ok(v), _) => Ok(v),
        (Err(e), None) => Err(e),
        (Err(e), Some(fb)) => {
            // The registry path was chosen in the deleted fork's settings, not the fallback
            // workspace's, and resolution here checks no permission: only borrow a resource
            // the fallback workspace's own storage or ducklake settings already use.
            if !storage_settings_name_resource(db, fb, resource_path).await? {
                return Err(e);
            }
            windmill_common::workspaces::transform_json_value_unchecked(
                &serde_json::Value::String(format!("$res:{resource_path}")),
                fb,
                db,
            )
            .await
        }
    }
}

async fn storage_settings_name_resource(db: &DB, w_id: &str, resource_path: &str) -> Result<bool> {
    let settings = sqlx::query_scalar::<_, Option<serde_json::Value>>(
        "SELECT jsonb_build_array(large_file_storage, ducklake) FROM workspace_settings \
         WHERE workspace_id = $1",
    )
    .bind(w_id)
    .fetch_optional(db)
    .await?
    .flatten();
    fn names(v: &serde_json::Value, path: &str) -> bool {
        match v {
            serde_json::Value::String(s) => s.strip_prefix("$res:").unwrap_or(s) == path,
            serde_json::Value::Array(a) => a.iter().any(|v| names(v, path)),
            serde_json::Value::Object(o) => o.values().any(|v| names(v, path)),
            _ => false,
        }
    }
    Ok(settings.is_some_and(|s| names(&s, resource_path)))
}

/// Delete every object under the fork's data prefix in the pre-resolved storage. Requires the
/// `parquet` (object store) feature; without it the metadata schema is still dropped and the
/// unreachable data files are left for manual cleanup.
#[cfg(feature = "parquet")]
async fn delete_fork_ducklake_data(
    lfs: windmill_types::s3::LargeFileStorage,
    resource_value: serde_json::Value,
    data_path: &str,
) -> Result<()> {
    use futures::{StreamExt, TryStreamExt};

    let store = windmill_object_store::build_object_store_client(
        &windmill_object_store::lfs_to_object_store_resource(&lfs, resource_value)?,
    )
    .await?;

    let prefix = windmill_object_store::object_store_reexports::Path::from(
        data_path.trim_matches('/').to_string(),
    );
    let locations: Vec<_> = store
        .list(Some(&prefix))
        .map_ok(|m| m.location)
        .try_collect()
        .await
        .map_err(windmill_object_store::object_store_error_to_error)?;
    // The object_store crate evaluates list prefixes on a path-SEGMENT basis (`a/b` does not
    // match `a/bc/…`), so sibling fork segments sharing a string prefix are already excluded.
    // Filter anyway — deletion must not depend on a listing implementation detail.
    let boundary = format!("{}/", prefix.as_ref());
    let locations: Vec<_> = locations
        .into_iter()
        .filter(|l| l.as_ref().starts_with(&boundary))
        .collect();
    // 1000-object chunks: S3 DeleteObjects caps a batch at 1000 keys.
    for chunk in locations.chunks(1000) {
        store
            .delete_stream(futures::stream::iter(chunk.iter().cloned().map(Ok)).boxed())
            .try_collect::<Vec<_>>()
            .await
            .map_err(windmill_object_store::object_store_error_to_error)?;
    }
    Ok(())
}

#[cfg(not(feature = "parquet"))]
async fn delete_fork_ducklake_data(
    _lfs: windmill_types::s3::LargeFileStorage,
    _resource_value: serde_json::Value,
    _data_path: &str,
) -> Result<()> {
    Err(Error::internal_err(
        "object storage support (parquet feature) is not compiled in".to_string(),
    ))
}

/// A storage a fork isolated, resolved while its `$res:` still exists.
pub(crate) struct PreparedForkStoragePurge {
    storage: String,
    store: std::result::Result<(windmill_types::s3::LargeFileStorage, serde_json::Value), String>,
}

/// Read-only: one entry per `fork_storage_namespace` row of `w_id`. `res_fallback_w_id` as in
/// [`prepare_fork_ducklake_cleanups`].
pub(crate) async fn prepare_fork_storage_purges(
    db: &DB,
    w_id: &str,
    res_fallback_w_id: Option<&str>,
) -> Result<Vec<PreparedForkStoragePurge>> {
    let rows = sqlx::query!(
        "SELECT storage, storage_ref FROM fork_storage_namespace WHERE workspace_id = $1",
        w_id
    )
    .fetch_all(db)
    .await?;
    let mut prepared = Vec::with_capacity(rows.len());
    for row in rows {
        let storage = Some(row.storage.as_str()).filter(|s| !s.is_empty());
        let store = resolve_fork_storage(db, w_id, res_fallback_w_id, storage, &row.storage_ref)
            .await
            .map_err(|e| e.to_string());
        prepared.push(PreparedForkStoragePurge { storage: row.storage, store });
    }
    Ok(prepared)
}

/// [`purge_fork_storages`] under the lock same-id fork creation takes, unless a workspace with
/// that id exists again: the rows are then the new fork's, and its creation already purged the
/// ones it found.
pub(crate) async fn purge_fork_storages_unless_live(
    db: &DB,
    w_id: &str,
    prepared: Vec<PreparedForkStoragePurge>,
) -> Result<Vec<String>> {
    // The lock only orders a purge against a same-id fork write; with nothing to purge, waiting
    // on it would only hold fork creation's answer behind such a write.
    if prepared.is_empty() {
        return Ok(vec![]);
    }
    let mut lock = db.begin().await?;
    sqlx::query("SELECT pg_advisory_xact_lock(hashtext('fork:' || $1))")
        .bind(w_id)
        .execute(&mut *lock)
        .await?;
    let live = sqlx::query_scalar!(
        "SELECT EXISTS (SELECT 1 FROM workspace WHERE id = $1)",
        w_id
    )
    .fetch_one(&mut *lock)
    .await?
    .unwrap_or(false);
    let errors = if live {
        vec![]
    } else {
        purge_fork_storages(db, w_id, prepared).await
    };
    lock.commit().await?;
    Ok(errors)
}

/// Delete everything under the fork's `__wm_forks/<segment>/` in each prepared storage, then its
/// registry row. Returns one message per storage that could not be purged; its row survives.
async fn purge_fork_storages(
    db: &DB,
    w_id: &str,
    prepared: Vec<PreparedForkStoragePurge>,
) -> Vec<String> {
    let area = format!(
        "{}/{}",
        windmill_common::workspaces::FORK_DUCKLAKE_DATA_DIR,
        windmill_common::workspaces::fork_data_dir_segment(w_id)
    );
    let mut errors = vec![];
    for p in prepared {
        let name = if p.storage.is_empty() {
            "default storage"
        } else {
            p.storage.as_str()
        };
        let purged = match p.store {
            Ok((lfs, value)) => delete_fork_ducklake_data(lfs, value, &area)
                .await
                .map_err(|e| e.to_string()),
            Err(e) => Err(e),
        };
        if let Err(e) = purged {
            errors.push(format!("{name}: {e}"));
            continue;
        }
        if let Err(e) = sqlx::query!(
            "DELETE FROM fork_storage_namespace WHERE workspace_id = $1 AND storage = $2",
            w_id,
            p.storage
        )
        .execute(db)
        .await
        {
            errors.push(format!("{name}: removing registry row: {e}"));
        }
    }
    windmill_common::fork_storage::invalidate_fork_storage_keys_cache(w_id);
    errors
}

/// On the cloud no customer is a superadmin, so a workspace's own admins may delete it.
async fn require_cloud_self_serve_deletion(db: &DB, authed: &ApiAuthed, w_id: &str) -> Result<()> {
    if !windmill_api_auth::is_own_admin_of_other_workspace(db, authed, w_id).await? {
        return Err(Error::PermissionDenied(
            "Deleting this workspace requires being one of its admins".to_string(),
        ));
    }
    windmill_api_auth::require_unrestricted_credentials(db, authed, "Deleting a workspace").await?;
    // The Stripe customer is only known from the workspace's settings: deleting them under a live
    // subscription leaves it invoicing with no billing portal to cancel it from. An enterprise
    // arrangement sets `premium` with no plan, and is not for one admin to end.
    let (premium, plan) = sqlx::query_as::<_, (bool, Option<String>)>(
        "SELECT workspace.premium, workspace_settings.plan FROM workspace
         LEFT JOIN workspace_settings ON workspace_settings.workspace_id = workspace.id
         WHERE workspace.id = $1",
    )
    .bind(w_id)
    .fetch_one(db)
    .await?;
    match plan.as_deref() {
        Some("team_canceled") => Ok(()),
        Some(_) => Err(Error::BadRequest(format!(
            "Workspace {w_id} is on a paid plan. Cancel its subscription from its billing settings before deleting it, or contact support@windmill.dev if it is archived."
        ))),
        None if premium => Err(Error::BadRequest(format!(
            "Workspace {w_id} is on an enterprise plan. Contact support@windmill.dev to delete it."
        ))),
        None => Ok(()),
    }
}

/// Destroying an ATTACHED dev workspace (or its data environments) must be a prod-admin
/// action, not just the dev's own owner (dev ownership can diverge from prod's) — mirrors
/// detach_dev_workspace. Shared by `delete_workspace` and `drop_forked_ducklake_namespaces`
/// so the two gates cannot drift: the sidebar calls the drop endpoint BEFORE deleteWorkspace,
/// and a weaker gate on the drop would let a non-prod-admin dev owner destroy the live dev's
/// materializations and then have the deletion itself rejected. No-op for non-dev workspaces.
async fn require_prod_admin_for_dev_workspace(
    db: &DB,
    authed: &ApiAuthed,
    w_id: &str,
) -> Result<()> {
    if let Some(prod) = sqlx::query_scalar!(
        "SELECT parent_workspace_id FROM workspace WHERE id = $1 AND is_dev_workspace",
        w_id
    )
    .fetch_optional(db)
    .await?
    .flatten()
    {
        if !windmill_api_auth::is_own_admin_of_other_workspace(db, authed, &prod).await? {
            return Err(Error::PermissionDenied(format!(
                "Destroying dev workspace '{w_id}' or its data requires being an admin of its parent prod workspace '{prod}' (or a superadmin)"
            )));
        }
    }
    Ok(())
}

async fn is_workspace_owner(
    authed: &ApiAuthed,
    w_id: &str,
    tx: &mut Transaction<'_, Postgres>,
) -> Result<bool> {
    let owner = sqlx::query_scalar!(
        "SELECT owner::text AS \"owner!\" FROM workspace WHERE id = $1",
        w_id
    )
    .fetch_optional(&mut **tx)
    .await?;
    Ok(owner.map(|o| o == authed.email).unwrap_or(false))
}

/// Whether a workspace is a fork or dev workspace. Both set `parent_workspace_id`, but a fork
/// outlives its parent (the FK is `ON DELETE SET NULL`), so the flag the fork route sets is read
/// too. Gates owner-self-delete, which is permitted for forks/dev workspaces but requires
/// superadmin otherwise.
async fn workspace_is_fork(db: &DB, w_id: &str) -> Result<bool> {
    Ok(sqlx::query_scalar::<_, bool>(
        "SELECT parent_workspace_id IS NOT NULL OR is_fork FROM workspace WHERE id = $1",
    )
    .bind(w_id)
    .fetch_optional(db)
    .await?
    .unwrap_or(false))
}

/// Every table holding rows of a workspace under its id that no foreign key with `ON DELETE
/// CASCADE` removes, with the column naming the id, in the order they are deleted (several have a
/// plain foreign key to `workspace`, or to a table listed after them). An id is taken again once
/// freed, so a row left here belongs to its next holder. `workspace_deletion_covers_every_table`
/// fails for a new table that is in none of these lists.
pub(crate) const WORKSPACE_ROWS: &[(&str, &str)] = &[
    ("ai_agent_memory", "workspace_id"),
    ("ai_memory_turn", "workspace_id"),
    ("flow_conversation", "workspace_id"),
    ("workspace_env", "workspace_id"),
    ("dependency_map", "workspace_id"),
    ("macro_usage", "workspace_id"),
    ("macro_definition", "workspace_id"),
    ("v2_job_queue", "workspace_id"),
    ("dispatch_event", "workspace_id"),
    ("job_resolution", "workspace_id"),
    ("job_token", "workspace_id"),
    ("v2_job", "workspace_id"),
    ("v2_job_completed", "workspace_id"),
    ("job_stats", "workspace_id"),
    ("runnable_job_stats", "workspace_id"),
    ("capture", "workspace_id"),
    ("draft", "workspace_id"),
    ("workspace_runnable_dependencies", "workspace_id"),
    ("workspace_dependencies", "workspace_id"),
    ("script", "workspace_id"),
    ("flow", "workspace_id"),
    ("flow_version", "workspace_id"),
    ("flow_node", "workspace_id"),
    ("app_bundles", "w_id"),
    ("app", "workspace_id"),
    ("raw_app", "workspace_id"),
    ("input", "workspace_id"),
    ("variable", "workspace_id"),
    ("resource_version", "workspace_id"),
    ("resource", "workspace_id"),
    ("schedule", "workspace_id"),
    ("deployment_metadata", "workspace_id"),
    ("favorite", "workspace_id"),
    ("usr", "workspace_id"),
    ("role_seat", "workspace_id"),
    ("resource_type", "workspace_id"),
    ("workspace_invite", "workspace_id"),
    ("usr_to_group", "workspace_id"),
    ("group_permission_history", "workspace_id"),
    ("group_", "workspace_id"),
    ("folder_permission_history", "workspace_id"),
    ("folder", "workspace_id"),
    ("account", "workspace_id"),
    ("workspace_key", "workspace_id"),
    ("workspace_settings", "workspace_id"),
    // Also moves an instance-wide figure: the guest allowance and the seats past it are counted
    // over every workspace's rows.
    ("guest_activity", "workspace_id"),
    ("token", "workspace_id"),
    ("unique_ext_jwt_token", "workspace_id"),
    ("mcp_oauth_refresh_token", "workspace_id"),
    ("mcp_oauth_server_code", "workspace_id"),
    ("http_trigger", "workspace_id"),
    ("mcp_toolset", "workspace_id"),
    ("websocket_trigger", "workspace_id"),
    ("kafka_pending_commits", "workspace_id"),
    ("kafka_trigger", "workspace_id"),
    ("mqtt_trigger", "workspace_id"),
    ("gcp_trigger", "workspace_id"),
    ("azure_trigger", "workspace_id"),
    ("email_trigger", "workspace_id"),
    ("slack_agent_channel", "workspace_id"),
    ("slack_thread_agent", "workspace_id"),
    ("slack_answered_message", "workspace_id"),
    ("github_app_repo_approval", "workspace_id"),
    ("eval_experiment", "workspace_id"),
    ("eval_case", "workspace_id"),
    ("alerts", "workspace_id"),
    ("raw_script_temp", "workspace_id"),
    ("workspace_diff", "source_workspace_id"),
    ("workspace_diff", "fork_workspace_id"),
    ("workspace_diff_full_scan", "source_workspace_id"),
    ("workspace_diff_full_scan", "fork_workspace_id"),
    ("skip_workspace_diff_tally", "workspace_id"),
];

/// Tables keyed by job id that also carry the job's workspace id, deleted with the workspace's jobs
/// through the job id, which they are indexed on, before `v2_job`.
pub(crate) const JOB_ROWS: &[&str] = &[
    "job_logs",
    "job_perms",
    "job_result_stream",
    "job_result_stream_v2",
    "job_delete_schedule",
    "ai_agent_checkpoint",
];

/// Columns holding a workspace id whose rows are kept when that workspace is deleted, and why.
#[cfg(test)]
pub(crate) const KEPT_ON_DELETE: &[(&str, &str, &str)] = &[
    // The instance's record, read by superadmins. A workspace reads its own from its
    // `created_at` on, so a later holder of the id does not read these.
    ("audit_partitioned", "workspace_id", "audit log"),
    (
        "audit",
        "workspace_id",
        "audit log being moved to audit_partitioned",
    ),
    // Ledgers of the cleanup that runs after the delete commits, retried by the next fork
    // created under the id.
    (
        "fork_ducklake_namespace",
        "workspace_id",
        "post-commit cleanup ledger",
    ),
    (
        "fork_storage_namespace",
        "workspace_id",
        "post-commit cleanup ledger",
    ),
    (
        "workspace_fork_creation",
        "fork_workspace_id",
        "replaced by the next fork creation",
    ),
    (
        "workspace_fork_creation",
        "parent_workspace_id",
        "replaced by the next fork creation",
    ),
    (
        "workspace_id_release",
        "workspace_id",
        "the record of the id's last holder",
    ),
    (
        "workspace_id_release",
        "parent_workspace_id",
        "the record of the id's last holder",
    ),
    (
        "workspace",
        "parent_workspace_id",
        "set to NULL by its foreign key",
    ),
    (
        "remote_deploy_token",
        "remote_workspace_id",
        "a workspace of another instance",
    ),
    (
        "worker_ping",
        "current_job_workspace_id",
        "the job a worker runs now",
    ),
];

/// Clears rows that older versions' deletion left under `w_id`, before a workspace takes the id.
/// Only for an id used before, which its release, audit or usage rows show (no deletion removes
/// them): several listed tables have no index on the workspace id, so a full pass scans them.
pub(crate) async fn delete_leftover_rows(
    tx: &mut Transaction<'_, Postgres>,
    w_id: &str,
) -> Result<()> {
    let used_before = sqlx::query_scalar::<_, bool>(
        "SELECT EXISTS(SELECT 1 FROM workspace_id_release WHERE workspace_id = $1)
             OR EXISTS(SELECT 1 FROM audit_partitioned WHERE workspace_id = $1)
             OR EXISTS(SELECT 1 FROM usage WHERE id = $1 AND is_workspace)",
    )
    .bind(w_id)
    .fetch_one(&mut **tx)
    .await?;
    if used_before {
        delete_workspace_rows(tx, w_id).await?;
    }
    Ok(())
}

/// Deletes every row the workspace `w_id` owns under its id, its row in `workspace` excepted.
pub(crate) async fn delete_workspace_rows(
    tx: &mut Transaction<'_, Postgres>,
    w_id: &str,
) -> Result<()> {
    // dispatch_event / flow_conversation_message / zombie_job_counter no longer cascade from
    // v2_job (see migration drop_v2_job_side_table_cascades); deleted before v2_job so the
    // workspace's jobs leave no orphan side rows. One round-trip, scanning v2_job once.
    let job_rows = JOB_ROWS
        .iter()
        .map(|t| format!("_{t} AS (DELETE FROM {t} WHERE job_id IN (SELECT id FROM ids)),"))
        .collect::<String>();
    sqlx::query(&format!(
        "WITH ids AS (SELECT id FROM v2_job WHERE workspace_id = $1), {job_rows}
              _fc AS (DELETE FROM flow_conversation_message WHERE job_id IN (SELECT id FROM ids))
         DELETE FROM zombie_job_counter WHERE job_id IN (SELECT id FROM ids)"
    ))
    .bind(w_id)
    .execute(&mut **tx)
    .await?;
    for (table, column) in WORKSPACE_ROWS {
        sqlx::query(&format!("DELETE FROM {table} WHERE {column} = $1"))
            .bind(w_id)
            .execute(&mut **tx)
            .await?;
    }
    // Keyed by the id itself: the job and seat counts the free tier limits.
    sqlx::query("DELETE FROM usage WHERE id = $1 AND is_workspace")
        .bind(w_id)
        .execute(&mut **tx)
        .await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{
        delete_workspace_rows, drop_database_with_sessions, JOB_ROWS, KEPT_ON_DELETE,
        WORKSPACE_ROWS,
    };
    use windmill_common::pg_params::typed;

    /// A column holding a workspace id is removed with the workspace, by a cascading foreign key or
    /// by `delete_workspace_rows`, or is kept on purpose.
    #[sqlx::test(migrations = "../migrations")]
    async fn workspace_deletion_covers_every_table(pool: sqlx::PgPool) {
        let columns: Vec<(String, String)> = sqlx::query_as(
            "SELECT c.relname::text, a.attname::text
             FROM pg_attribute a
             JOIN pg_class c ON c.oid = a.attrelid
             JOIN pg_namespace n ON n.oid = c.relnamespace
             WHERE n.nspname = 'public' AND c.relkind IN ('r', 'p') AND NOT c.relispartition
               AND a.attnum > 0 AND NOT a.attisdropped
               AND (a.attname = 'w_id' OR a.attname LIKE '%workspace_id')
               AND NOT EXISTS (
                   SELECT 1 FROM pg_constraint f
                   WHERE f.contype = 'f' AND f.conrelid = c.oid AND f.confdeltype = 'c'
                     AND f.conkey = ARRAY[a.attnum]
                     AND f.confrelid = 'workspace'::regclass)
             ORDER BY 1, 2",
        )
        .fetch_all(&pool)
        .await
        .unwrap();
        let handled = |table: &str, column: &str| {
            WORKSPACE_ROWS.contains(&(table, column))
                || (column == "workspace_id" && JOB_ROWS.contains(&table))
                || KEPT_ON_DELETE
                    .iter()
                    .any(|(t, c, _)| *t == table && *c == column)
        };
        let missing: Vec<String> = columns
            .iter()
            .filter(|(t, c)| !handled(t, c))
            .map(|(t, c)| format!("{t}.{c}"))
            .collect();
        assert!(
            missing.is_empty(),
            "not removed when a workspace is deleted: {missing:?}. Add each to WORKSPACE_ROWS \
             (or JOB_ROWS), give it a cascading foreign key to workspace, or list it in \
             KEPT_ON_DELETE with the reason"
        );

        let mut tx = pool.begin().await.unwrap();
        delete_workspace_rows(&mut tx, "test-workspace")
            .await
            .unwrap();
    }

    #[sqlx::test(migrations = false)]
    async fn a_database_is_dropped_under_a_connected_session(pool: sqlx::PgPool) {
        let mut config: tokio_postgres::Config =
            std::env::var("DATABASE_URL").unwrap().parse().unwrap();
        let test_db = pool.connect_options().get_database().unwrap().to_string();
        let (client, connection) = config
            .dbname(&test_db)
            .connect(tokio_postgres::NoTls)
            .await
            .unwrap();
        tokio::spawn(connection);
        // The test database's name already fills an identifier.
        let held_db = format!("held_{}", &test_db[test_db.len().saturating_sub(40)..]);
        client
            .execute_typed(&format!("CREATE DATABASE \"{held_db}\""), &[])
            .await
            .unwrap();
        let (_session, connection) = config
            .dbname(&held_db)
            .connect(tokio_postgres::NoTls)
            .await
            .unwrap();
        tokio::spawn(connection);

        drop_database_with_sessions(&client, &held_db)
            .await
            .unwrap();

        let left = client
            .query_typed_one(
                "SELECT count(*) FROM pg_database WHERE datname = $1",
                &[typed(&held_db)],
            )
            .await
            .unwrap()
            .get::<_, i64>(0);
        assert_eq!(left, 0);
    }
}
