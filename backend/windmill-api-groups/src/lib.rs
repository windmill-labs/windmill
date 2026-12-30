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
    let in_use: bool = sqlx::query_scalar(&LEFTOVERS_QUERY)
        .bind(w_id)
        .bind(principal)
        .fetch_one(db)
        .await?;
    if in_use {
        return Err(Error::BadRequest(format!(
            "Items or permissions still refer to {principal}. Only a workspace admin can create it again."
        )));
    }
    Ok(())
}

/// Tables whose RLS policies grant by the folder or group name in `path`, plus `draft`.
/// `test_name_leftover_tables_cover_schema` fails when a table granting by name is in neither
/// this list nor `NAME_LEFTOVER_EXCLUDED`.
pub const NAME_LEFTOVER_PATH_TABLES: &[&str] = &[
    "script",
    "flow",
    "app",
    "raw_app",
    "resource",
    "variable",
    "eval_dataset",
    "schedule",
    "draft",
    "http_trigger",
    "websocket_trigger",
    "kafka_trigger",
    "postgres_trigger",
    "mqtt_trigger",
    "amqp_trigger",
    "nats_trigger",
    "sqs_trigger",
    "gcp_trigger",
    "azure_trigger",
    "email_trigger",
    "capture_config",
    "capture",
    "mcp_toolset",
];

/// Tables with an `extra_perms` column, whose keys name `g/<group>` principals.
pub const NAME_LEFTOVER_EXTRA_PERMS_TABLES: &[&str] = &[
    "script",
    "flow",
    "app",
    "raw_app",
    "resource",
    "variable",
    "eval_dataset",
    "schedule",
    "group_",
    "folder",
    "volume",
    "http_trigger",
    "websocket_trigger",
    "kafka_trigger",
    "postgres_trigger",
    "mqtt_trigger",
    "amqp_trigger",
    "nats_trigger",
    "sqs_trigger",
    "gcp_trigger",
    "azure_trigger",
    "email_trigger",
    "mcp_toolset",
];

/// History is left out: no index serves a prefix match on its path, and `trigger_history` is
/// never pruned, so counting it would lock a name for good.
pub const NAME_LEFTOVER_EXCLUDED: &[&str] = &["v2_job", "trigger_history"];

static LEFTOVERS_QUERY: std::sync::LazyLock<String> = std::sync::LazyLock::new(|| {
    let path = NAME_LEFTOVER_PATH_TABLES.iter().map(|t| {
        format!(
            "EXISTS(SELECT 1 FROM {t} WHERE workspace_id = $1 AND starts_with(path, $2 || '/'))"
        )
    });
    let perms = NAME_LEFTOVER_EXTRA_PERMS_TABLES
        .iter()
        .map(|t| format!("EXISTS(SELECT 1 FROM {t} WHERE workspace_id = $1 AND extra_perms ? $2)"));
    let other = [
        "EXISTS(SELECT 1 FROM folder WHERE workspace_id = $1 AND $2 = ANY(owners))".to_string(),
        "EXISTS(SELECT 1 FROM folder WHERE workspace_id = $1 \
         AND default_permissioned_as @> jsonb_build_array(jsonb_build_object('permissioned_as', $2)))"
            .to_string(),
        "EXISTS(SELECT 1 FROM workspace_protection_rule WHERE workspace_id = $1 \
         AND starts_with($2, 'g/') AND (substr($2, 3) = ANY(bypass_groups) \
         OR EXISTS(SELECT 1 FROM jsonb_array_elements(kind_bypassers) b WHERE b->'groups' ? substr($2, 3))))"
            .to_string(),
    ];
    format!(
        "SELECT {}",
        path.chain(perms)
            .chain(other)
            .collect::<Vec<_>>()
            .join(" OR ")
    )
});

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
