pub mod access;
pub mod folder_history;
pub mod folders;
pub mod granular_acls;
pub mod groups;

use windmill_api_auth::ApiAuthed;
use windmill_common::{error::Error, worker::CLOUD_HOSTED, DB};

/// Refuses a non-admin the name of a folder or group (`principal` is `f/<name>` or `g/<name>`)
/// while anything still refers to it. Access to items under `<principal>/`, and every grant to
/// `g/<name>`, is decided by the name alone, so whoever creates the name inherits them; deleting a
/// folder or group removes none of these. Runs on the root pool: without the folder or group row,
/// RLS hides exactly the rows it looks for.
pub(crate) async fn refuse_name_with_leftovers(
    authed: &ApiAuthed,
    db: &DB,
    w_id: &str,
    principal: &str,
) -> Result<(), Error> {
    if authed.is_admin {
        return Ok(());
    }
    // The path tables are those whose RLS policies grant by folder or group name, plus drafts.
    // Job history is left out: no index serves a prefix match on `runnable_path` under a non-C
    // collation, so probing it scans every run of the workspace.
    let in_use = sqlx::query_scalar!(
        r#"SELECT
            EXISTS(SELECT 1 FROM script WHERE workspace_id = $1 AND starts_with(path, $2 || '/'))
            OR EXISTS(SELECT 1 FROM flow WHERE workspace_id = $1 AND starts_with(path, $2 || '/'))
            OR EXISTS(SELECT 1 FROM app WHERE workspace_id = $1 AND starts_with(path, $2 || '/'))
            OR EXISTS(SELECT 1 FROM raw_app WHERE workspace_id = $1 AND starts_with(path, $2 || '/'))
            OR EXISTS(SELECT 1 FROM resource WHERE workspace_id = $1 AND starts_with(path, $2 || '/'))
            OR EXISTS(SELECT 1 FROM variable WHERE workspace_id = $1 AND starts_with(path, $2 || '/'))
            OR EXISTS(SELECT 1 FROM eval_dataset WHERE workspace_id = $1 AND starts_with(path, $2 || '/'))
            OR EXISTS(SELECT 1 FROM schedule WHERE workspace_id = $1 AND starts_with(path, $2 || '/'))
            OR EXISTS(SELECT 1 FROM draft WHERE workspace_id = $1 AND starts_with(path, $2 || '/'))
            OR EXISTS(SELECT 1 FROM http_trigger WHERE workspace_id = $1 AND starts_with(path, $2 || '/'))
            OR EXISTS(SELECT 1 FROM websocket_trigger WHERE workspace_id = $1 AND starts_with(path, $2 || '/'))
            OR EXISTS(SELECT 1 FROM kafka_trigger WHERE workspace_id = $1 AND starts_with(path, $2 || '/'))
            OR EXISTS(SELECT 1 FROM postgres_trigger WHERE workspace_id = $1 AND starts_with(path, $2 || '/'))
            OR EXISTS(SELECT 1 FROM mqtt_trigger WHERE workspace_id = $1 AND starts_with(path, $2 || '/'))
            OR EXISTS(SELECT 1 FROM amqp_trigger WHERE workspace_id = $1 AND starts_with(path, $2 || '/'))
            OR EXISTS(SELECT 1 FROM nats_trigger WHERE workspace_id = $1 AND starts_with(path, $2 || '/'))
            OR EXISTS(SELECT 1 FROM sqs_trigger WHERE workspace_id = $1 AND starts_with(path, $2 || '/'))
            OR EXISTS(SELECT 1 FROM gcp_trigger WHERE workspace_id = $1 AND starts_with(path, $2 || '/'))
            OR EXISTS(SELECT 1 FROM azure_trigger WHERE workspace_id = $1 AND starts_with(path, $2 || '/'))
            OR EXISTS(SELECT 1 FROM email_trigger WHERE workspace_id = $1 AND starts_with(path, $2 || '/'))
            OR EXISTS(SELECT 1 FROM trigger_history WHERE workspace_id = $1 AND starts_with(path, $2 || '/'))
            OR EXISTS(SELECT 1 FROM capture_config WHERE workspace_id = $1 AND starts_with(path, $2 || '/'))
            OR EXISTS(SELECT 1 FROM capture WHERE workspace_id = $1 AND starts_with(path, $2 || '/'))
            OR EXISTS(SELECT 1 FROM script WHERE workspace_id = $1 AND extra_perms ? $2)
            OR EXISTS(SELECT 1 FROM flow WHERE workspace_id = $1 AND extra_perms ? $2)
            OR EXISTS(SELECT 1 FROM app WHERE workspace_id = $1 AND extra_perms ? $2)
            OR EXISTS(SELECT 1 FROM raw_app WHERE workspace_id = $1 AND extra_perms ? $2)
            OR EXISTS(SELECT 1 FROM resource WHERE workspace_id = $1 AND extra_perms ? $2)
            OR EXISTS(SELECT 1 FROM variable WHERE workspace_id = $1 AND extra_perms ? $2)
            OR EXISTS(SELECT 1 FROM eval_dataset WHERE workspace_id = $1 AND extra_perms ? $2)
            OR EXISTS(SELECT 1 FROM schedule WHERE workspace_id = $1 AND extra_perms ? $2)
            OR EXISTS(SELECT 1 FROM group_ WHERE workspace_id = $1 AND extra_perms ? $2)
            OR EXISTS(SELECT 1 FROM folder WHERE workspace_id = $1 AND (extra_perms ? $2 OR $2 = ANY(owners)))
            OR EXISTS(SELECT 1 FROM volume WHERE workspace_id = $1 AND extra_perms ? $2)
            OR EXISTS(SELECT 1 FROM http_trigger WHERE workspace_id = $1 AND extra_perms ? $2)
            OR EXISTS(SELECT 1 FROM websocket_trigger WHERE workspace_id = $1 AND extra_perms ? $2)
            OR EXISTS(SELECT 1 FROM kafka_trigger WHERE workspace_id = $1 AND extra_perms ? $2)
            OR EXISTS(SELECT 1 FROM postgres_trigger WHERE workspace_id = $1 AND extra_perms ? $2)
            OR EXISTS(SELECT 1 FROM mqtt_trigger WHERE workspace_id = $1 AND extra_perms ? $2)
            OR EXISTS(SELECT 1 FROM amqp_trigger WHERE workspace_id = $1 AND extra_perms ? $2)
            OR EXISTS(SELECT 1 FROM nats_trigger WHERE workspace_id = $1 AND extra_perms ? $2)
            OR EXISTS(SELECT 1 FROM sqs_trigger WHERE workspace_id = $1 AND extra_perms ? $2)
            OR EXISTS(SELECT 1 FROM gcp_trigger WHERE workspace_id = $1 AND extra_perms ? $2)
            OR EXISTS(SELECT 1 FROM azure_trigger WHERE workspace_id = $1 AND extra_perms ? $2)
            OR EXISTS(SELECT 1 FROM email_trigger WHERE workspace_id = $1 AND extra_perms ? $2)
            OR EXISTS(SELECT 1 FROM workspace_protection_rule WHERE workspace_id = $1
                AND starts_with($2, 'g/') AND substr($2, 3) = ANY(bypass_groups))
            AS "in_use!""#,
        w_id,
        principal,
    )
    .fetch_one(db)
    .await?;
    if in_use {
        return Err(Error::BadRequest(format!(
            "Items or permissions still refer to {principal}. Only a workspace admin can create it again."
        )));
    }
    Ok(())
}

/// The public demo workspace on the managed cloud is kept clean and consistent by
/// restricting folder creation, item sharing, and group creation for non-admins.
/// `action` is a short noun phrase completing "… is disabled …" (e.g.
/// "Folder creation", "Sharing"). Returns `Err(BadRequest)` when the caller is blocked.
pub fn check_demo_workspace_restriction(
    authed: &ApiAuthed,
    w_id: &str,
    action: &str,
) -> Result<(), Error> {
    if *CLOUD_HOSTED && w_id == "demo" && !authed.is_admin {
        return Err(Error::BadRequest(format!(
            "{action} is disabled in the demo workspace. Create your own workspace to keep the demo clean and consistent."
        )));
    }
    Ok(())
}
