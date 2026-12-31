use axum::{
    extract::{Extension, Path},
    Json,
};
use serde::Deserialize;
use serde_json::value::RawValue;
use windmill_api_auth::{check_scopes, ApiAuthed};
use windmill_common::{
    db::{DbWithOptAuthed, UserDB, DB},
    error::{Error, JsonResult, Result},
    utils::{not_found_if_none, StripPath},
};
use windmill_store::{
    resources::{check_resource_var_ref_scope, explain_resource_perm_error},
    variables::get_value_internal,
};

/// A connected MCP server is a third party the user chose, reached over a
/// connection this request holds open: without a deadline one that never answers
/// pins an API worker and the chat turn behind it for as long as it likes.
const MCP_DEADLINE: std::time::Duration = std::time::Duration::from_secs(60);
/// Best-effort courtesy to the server, so it cannot extend the deadline above.
const MCP_SHUTDOWN_DEADLINE: std::time::Duration = std::time::Duration::from_secs(5);

async fn with_deadline<T>(
    what: &str,
    fut: impl std::future::Future<Output = Result<T>>,
) -> Result<T> {
    tokio::time::timeout(MCP_DEADLINE, fut).await.map_err(|_| {
        Error::ExecutionErr(format!(
            "MCP server did not answer within {}s ({what})",
            MCP_DEADLINE.as_secs()
        ))
    })?
}

/// Connect to the MCP server described by the `mcp` resource at `path`.
///
/// The caller is responsible for the scope check; everything else (resource
/// visibility, token resolution) goes through the caller's permissioned path so
/// the endpoint can never act as a confused deputy for a resource or secret the
/// caller cannot read.
async fn connect_mcp_client(
    authed: &ApiAuthed,
    db: &DB,
    user_db: &UserDB,
    w_id: &str,
    path: &str,
) -> Result<windmill_mcp::McpClient> {
    let mut tx = user_db.clone().begin(authed).await?;

    let resource_value_o = sqlx::query_scalar!(
        "SELECT value as \"value: sqlx::types::Json<Box<RawValue>>\" FROM resource WHERE path = $1 AND workspace_id = $2",
        path,
        w_id
    )
    .fetch_optional(&mut *tx)
    .await?;

    tx.commit().await?;

    if resource_value_o.is_none() {
        explain_resource_perm_error(path, w_id, db, authed).await?;
    }

    let resource_value = not_found_if_none(resource_value_o, "Resource", path)?
        .ok_or_else(|| Error::BadRequest(format!("Empty resource value for {}", path)))?;

    let mut mcp_resource =
        serde_json::from_str::<windmill_mcp::McpResource>(resource_value.0.get())
            .map_err(|e| Error::BadRequest(format!("Failed to parse MCP resource: {}", e)))?;

    // The token, URL and header secrets are read on the caller's behalf and sent to a URL
    // the resource chose, so each needs the same scope as a resource reference. The token
    // is checked before the OAuth refresh touches its variable.
    let token_var_path = mcp_resource
        .token
        .as_deref()
        .map(|t| t.trim_start_matches("$var:"))
        .filter(|p| !p.trim().is_empty());
    if let Some(token_var_path) = token_var_path {
        check_resource_var_ref_scope(authed, path, token_var_path)?;
    }
    let referenced = token_var_path.into_iter().chain(
        std::iter::once(&mcp_resource.url)
            .chain(mcp_resource.headers.iter().flatten().map(|(_, v)| v))
            .filter_map(|v| v.strip_prefix("$var:")),
    );
    for var_path in referenced.collect::<Vec<_>>() {
        check_editor_can_read(authed, db, user_db, w_id, path, var_path).await?;
    }

    #[cfg(feature = "oauth2")]
    {
        tracing::info!("Checking if token needs refresh before creating MCP client");
        if let Some(token_var_path) = token_var_path {
            let token_info = sqlx::query!(
                r#"
            SELECT
                variable.account as account_id,
                (now() > account.expires_at) as "is_expired: bool"
            FROM variable
            LEFT JOIN account ON variable.account = account.id AND account.workspace_id = $2
            WHERE variable.path = $1 AND variable.workspace_id = $2
            "#,
                token_var_path,
                w_id
            )
            .fetch_optional(db)
            .await?;

            if let Some(info) = token_info {
                if let (Some(account_id), Some(true)) = (info.account_id, info.is_expired) {
                    if let Err(e) = crate::oauth2_oss::_refresh_token(
                        token_var_path,
                        w_id,
                        account_id,
                        db,
                        false,
                    )
                    .await
                    {
                        tracing::warn!(
                        "Failed to refresh token for MCP resource: {}. Proceeding with possibly expired token.",
                        e
                    );
                    }
                }
            }
        }
    }

    // Resolve the token through the caller's permissioned (RLS + audit) path so
    // a developer cannot exfiltrate a secret they are not allowed to read by
    // pointing an MCP resource's token at it.
    let token = if let Some(token_var_path) = token_var_path {
        let db_authed = DbWithOptAuthed::from_authed(authed, db.clone(), Some(user_db.clone()));
        Some(get_value_internal(&db_authed, w_id, token_var_path, false).await?)
    } else {
        None
    };

    // The URL and header secrets go through the same permissioned path as the token.
    for value in std::iter::once(&mut mcp_resource.url)
        .chain(mcp_resource.headers.iter_mut().flatten().map(|(_, v)| v))
    {
        if let Some(var_path) = value.strip_prefix("$var:") {
            check_resource_var_ref_scope(authed, path, var_path)?;
            let db_authed = DbWithOptAuthed::from_authed(authed, db.clone(), Some(user_db.clone()));
            *value = get_value_internal(&db_authed, w_id, var_path, false).await?;
        }
    }

    windmill_mcp::McpClient::from_resource(mcp_resource, token)
        .await
        .map_err(|e| Error::ExecutionErr(format!("Failed to connect to MCP server: {}", e)))
}

/// The variables an `mcp` resource names are read as the caller and sent to the URL it names, so
/// its last writer picks where the caller's values go. One resolves only when that writer could
/// read it too (or it is the resource's own linked variable): otherwise a writer of a shared
/// server could re-point it at another address and collect what its users can read.
async fn check_editor_can_read(
    authed: &ApiAuthed,
    db: &DB,
    user_db: &UserDB,
    w_id: &str,
    resource_path: &str,
    var_path: &str,
) -> Result<()> {
    if var_path == resource_path
        || var_path
            .strip_prefix(resource_path)
            .is_some_and(|suffix| suffix.starts_with('_'))
    {
        return check_editor_may_send_secret(authed, db, user_db, w_id, resource_path, var_path)
            .await;
    }
    let refused = || {
        Error::BadRequest(format!(
            "The MCP server {resource_path} names the variable {var_path}, which its last editor \
             cannot read. Ask someone with access to that variable to save the server again."
        ))
    };
    let Some(editor) = last_editor(authed, db, w_id, resource_path).await? else {
        return Err(refused());
    };
    if editor.username != authed.username {
        let mut tx = user_db.clone().begin(&editor).await?;
        let readable: bool = sqlx::query_scalar(
            "SELECT EXISTS(SELECT 1 FROM variable WHERE workspace_id = $1 AND path = $2)",
        )
        .bind(w_id)
        .bind(var_path)
        .fetch_one(&mut *tx)
        .await?;
        tx.commit().await?;
        if !readable {
            return Err(refused());
        }
    }
    check_editor_may_send_secret(authed, db, user_db, w_id, resource_path, var_path).await
}

/// A secret is sent to the URL the server's last editor chose, which is loading it: refused when
/// that editor's role may not load secrets, the resource's own linked variable included.
async fn check_editor_may_send_secret(
    authed: &ApiAuthed,
    db: &DB,
    user_db: &UserDB,
    w_id: &str,
    resource_path: &str,
    var_path: &str,
) -> Result<()> {
    let mut tx = user_db.clone().begin(authed).await?;
    let is_secret: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM variable WHERE workspace_id = $1 AND path = $2 AND is_secret)",
    )
    .bind(w_id)
    .bind(var_path)
    .fetch_one(&mut *tx)
    .await?;
    tx.commit().await?;
    if !is_secret {
        return Ok(());
    }
    let may_load = match last_editor(authed, db, w_id, resource_path).await? {
        Some(editor) => {
            windmill_store::variables::caller_may_load_secrets(db, w_id, &editor).await?
        }
        None => false,
    };
    if may_load {
        Ok(())
    } else {
        Err(Error::PermissionDenied(format!(
            "The MCP server {resource_path} sends the secret {var_path} to the address its last \
             editor chose, and that editor's role cannot load secret values. Ask someone whose \
             role can to save the server again."
        )))
    }
}

/// The identity of the resource's last editor, the caller's own when they are that editor, or
/// `None` when that editor is gone.
async fn last_editor(
    authed: &ApiAuthed,
    db: &DB,
    w_id: &str,
    resource_path: &str,
) -> Result<Option<ApiAuthed>> {
    let editor: Option<String> = sqlx::query_scalar(
        "SELECT COALESCE(
            (SELECT created_by FROM resource_version
             WHERE workspace_id = $1 AND path = $2 ORDER BY id DESC LIMIT 1),
            (SELECT created_by FROM resource WHERE workspace_id = $1 AND path = $2))",
    )
    .bind(w_id)
    .bind(resource_path)
    .fetch_one(db)
    .await?;
    let Some(editor) = editor else {
        return Ok(None);
    };
    if editor == authed.username {
        return Ok(Some(authed.clone()));
    }
    let email: Option<String> = sqlx::query_scalar(
        "SELECT email FROM usr WHERE workspace_id = $1 AND username = $2 AND NOT disabled",
    )
    .bind(w_id)
    .bind(&editor)
    .fetch_optional(db)
    .await?;
    let Some(email) = email else {
        return Ok(None);
    };
    Ok(
        windmill_api_auth::fetch_api_authed(editor, email, w_id, db, None)
            .await
            .ok(),
    )
}

async fn shutdown_mcp_client(client: windmill_mcp::McpClient) {
    match tokio::time::timeout(MCP_SHUTDOWN_DEADLINE, client.shutdown()).await {
        Ok(Err(e)) => tracing::warn!("Failed to shutdown MCP client: {}", e),
        Err(_) => tracing::warn!("MCP client shutdown timed out"),
        Ok(Ok(())) => {}
    }
}

pub(crate) async fn get_mcp_tools(
    authed: ApiAuthed,
    Extension(db): Extension<DB>,
    Extension(user_db): Extension<UserDB>,
    Path((w_id, path)): Path<(String, StripPath)>,
) -> JsonResult<Vec<serde_json::Value>> {
    let path = path.to_path();
    check_scopes(&authed, || format!("resources:read:{}", path))?;

    let client = with_deadline(
        "listing tools",
        connect_mcp_client(&authed, &db, &user_db, &w_id, path),
    )
    .await?;

    let tools: Vec<serde_json::Value> = client
        .available_tools()
        .iter()
        .map(|tool| {
            serde_json::to_value(tool)
                .map_err(|e| Error::ExecutionErr(format!("Failed to serialize MCP tool: {}", e)))
        })
        .collect::<Result<Vec<_>>>()?;

    shutdown_mcp_client(client).await;

    Ok(Json(tools))
}

#[derive(Deserialize)]
pub(crate) struct CallMcpToolRequest {
    tool: String,
    arguments: Option<Box<RawValue>>,
    /// Set by a caller that skipped the user's confirmation because it had
    /// listed the tool as read-only. Verified below against the live listing.
    read_only: Option<bool>,
}

/// `readOnlyHint` is the server's own claim, so this cannot tell a hostile
/// server from an honest one; what it guarantees is that the claim comes from
/// the server about to be called, not from a listing of whatever the resource
/// pointed at when the caller cached it.
fn tool_is_read_only(client: &windmill_mcp::McpClient, tool: &str) -> bool {
    client
        .available_tools()
        .iter()
        .find(|t| t.name.as_ref() == tool)
        .and_then(|t| t.annotations.as_ref())
        .and_then(|a| a.read_only_hint)
        .unwrap_or(false)
}

pub(crate) async fn call_mcp_tool(
    authed: ApiAuthed,
    Extension(db): Extension<DB>,
    Extension(user_db): Extension<UserDB>,
    Path((w_id, path)): Path<(String, StripPath)>,
    Json(req): Json<CallMcpToolRequest>,
) -> JsonResult<serde_json::Value> {
    let path = path.to_path();
    check_scopes(&authed, || format!("resources:write:{}", path))?;

    let arguments = req.arguments.as_ref().map(|a| a.get()).unwrap_or("{}");
    // One deadline over the whole exchange (connect, then call), so a server that
    // stalls after answering the handshake is bounded too.
    let (client, result) = with_deadline(&format!("calling {}", req.tool), async {
        let client = connect_mcp_client(&authed, &db, &user_db, &w_id, path).await?;
        if req.read_only == Some(true) && !tool_is_read_only(&client, &req.tool) {
            return Ok((client, None));
        }
        let result = client.call_tool(&req.tool, arguments).await;
        Ok((client, Some(result)))
    })
    .await?;

    shutdown_mcp_client(client).await;

    let Some(result) = result else {
        return Err(Error::BadRequest(format!(
            "MCP tool {} is not marked read-only by the server, it must be called as a tool that modifies data",
            req.tool
        )));
    };

    // A tool that ran but reported failure comes back as `Ok` with `isError:
    // true` in the payload; forwarding it verbatim lets the caller show the
    // server's own error text instead of a generic 500.
    let result = result
        .map_err(|e| Error::ExecutionErr(format!("Failed to call MCP tool {}: {}", req.tool, e)))?;

    Ok(Json(result))
}
