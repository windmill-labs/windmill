use axum::{
    extract::{Extension, Path, Query},
    routing::{delete, get, post},
    Json, Router,
};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use sqlx::types::Json as SqlxJson;
use std::collections::HashMap;
use std::sync::Arc;
use windmill_api_auth::{check_scopes, ApiAuthed};
use windmill_audit::{audit_oss::audit_log, ActionKind};
use windmill_common::{
    db::{UserDB, DB},
    error::{Error, JsonResult, Result},
    roles::MCP_ROLE_INSTRUCTIONS_MAX_CHARS,
    utils::{check_proper_path, StripPath},
    workspaces::require_deploy_allowed,
};

use crate::auth::AuthCache;

#[derive(Serialize, Deserialize, Debug, Clone)]
pub struct McpToolset {
    pub path: String,
    pub workspace_id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub summary: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub instructions: Option<String>,
    pub scripts: Vec<String>,
    pub flows: Vec<String>,
    pub enabled: bool,
    pub edited_by: String,
    pub email: String,
    pub edited_at: DateTime<Utc>,
    pub extra_perms: HashMap<String, bool>,
}

#[derive(Deserialize, Debug)]
pub struct CreateMcpToolset {
    pub path: String,
    #[serde(default)]
    pub summary: Option<String>,
    #[serde(default)]
    pub instructions: Option<String>,
    #[serde(default)]
    pub scripts: Vec<String>,
    #[serde(default)]
    pub flows: Vec<String>,
    #[serde(default = "default_true")]
    pub enabled: bool,
}

#[derive(Deserialize, Debug)]
pub struct UpdateMcpToolset {
    #[serde(default)]
    pub path: Option<String>,
    #[serde(default)]
    pub summary: Option<String>,
    #[serde(default)]
    pub instructions: Option<String>,
    #[serde(default)]
    pub scripts: Vec<String>,
    #[serde(default)]
    pub flows: Vec<String>,
    #[serde(default = "default_true")]
    pub enabled: bool,
}

#[derive(Deserialize, Debug)]
pub struct SetMcpToolsetEnabled {
    pub enabled: bool,
}

#[derive(Deserialize, Debug)]
pub struct PreviewMcpToolsetTools {
    #[serde(default)]
    pub scripts: Vec<String>,
    #[serde(default)]
    pub flows: Vec<String>,
}

#[derive(Deserialize)]
pub struct ListMcpToolsetsQuery {
    #[serde(default)]
    pub page: Option<usize>,
    #[serde(default)]
    pub per_page: Option<usize>,
    #[serde(default)]
    pub path_start: Option<String>,
}

fn default_true() -> bool {
    true
}

const MCP_TOOLSET_SUMMARY_MAX_CHARS: usize = 512;

pub fn validate_toolset_patterns(
    scripts: &[String],
    flows: &[String],
    summary: Option<&str>,
    instructions: Option<&str>,
) -> Result<()> {
    if scripts.is_empty() && flows.is_empty() {
        return Err(Error::BadRequest(
            "Select at least one script or flow pattern for this MCP toolset".to_string(),
        ));
    }
    if let Some(text) = summary {
        if text.trim().chars().count() > MCP_TOOLSET_SUMMARY_MAX_CHARS {
            return Err(Error::BadRequest(format!(
                "MCP toolset summary is limited to {MCP_TOOLSET_SUMMARY_MAX_CHARS} characters"
            )));
        }
    }
    if let Some(text) = instructions {
        if text.trim().chars().count() > MCP_ROLE_INSTRUCTIONS_MAX_CHARS {
            return Err(Error::BadRequest(format!(
                "MCP toolset instructions are limited to {MCP_ROLE_INSTRUCTIONS_MAX_CHARS} characters"
            )));
        }
    }
    for path in scripts.iter().chain(flows.iter()) {
        let base = path.strip_suffix("/*").unwrap_or(path);
        let usable = path == "*"
            || (!base.contains(['*', ',', ' '])
                && ["u/", "f/", "g/"]
                    .iter()
                    .any(|p| base.len() > p.len() && base.starts_with(p)));
        if !usable {
            return Err(Error::BadRequest(format!(
                "`{path}` is not a valid script or flow pattern: use `*`, a path, or `<folder path>/*`"
            )));
        }
    }
    Ok(())
}

async fn workspace_is_fork(db: &DB, workspace_id: &str) -> Result<bool> {
    let is_fork: Option<bool> = sqlx::query_scalar(
        "SELECT parent_workspace_id IS NOT NULL OR is_fork FROM workspace WHERE id = $1",
    )
    .bind(workspace_id)
    .fetch_optional(db)
    .await?;
    Ok(is_fork.unwrap_or(false))
}

fn clean_opt_string(v: Option<String>) -> Option<String> {
    v.and_then(|s| {
        let trimmed = s.trim();
        if trimmed.is_empty() {
            None
        } else {
            Some(trimmed.to_string())
        }
    })
}

pub fn workspaced_service() -> Router {
    Router::new()
        .route("/list", get(list_mcp_toolsets))
        .route("/get/{*path}", get(get_mcp_toolset))
        .route("/exists/{*path}", get(exists_mcp_toolset))
        .route("/create", post(create_mcp_toolset))
        .route("/update/{*path}", post(update_mcp_toolset))
        .route("/set_enabled/{*path}", post(set_mcp_toolset_enabled))
        .route("/delete/{*path}", delete(delete_mcp_toolset))
}

/// Read-only preview route kept outside `gate_operator_writes` so users with read access
/// to a toolset can inspect its resolved tools without needing trigger-manage rights.
pub fn workspaced_preview_service() -> Router {
    Router::new().route("/preview_tools", post(preview_mcp_toolset_tools))
}

async fn list_mcp_toolsets(
    authed: ApiAuthed,
    Extension(user_db): Extension<UserDB>,
    Path(w_id): Path<String>,
    Query(query): Query<ListMcpToolsetsQuery>,
) -> JsonResult<Vec<McpToolset>> {
    let per_page = query.per_page.unwrap_or(100).min(1000) as i64;
    let page = query.page.unwrap_or(1).max(1) as i64;
    let offset = (page - 1) * per_page;
    let mut tx = user_db.begin(&authed).await?;

    let rows = sqlx::query!(
        r#"
        SELECT
            path,
            workspace_id,
            summary,
            instructions,
            scripts,
            flows,
            enabled,
            edited_by,
            email,
            edited_at,
            extra_perms as "extra_perms: SqlxJson<HashMap<String, bool>>"
        FROM mcp_toolset
        WHERE workspace_id = $1
          AND ($2::text IS NULL OR starts_with(path, $2))
        ORDER BY path ASC
        LIMIT $3 OFFSET $4
        "#,
        w_id,
        query.path_start,
        per_page,
        offset
    )
    .fetch_all(&mut *tx)
    .await?;

    tx.commit().await?;

    let mut out = Vec::with_capacity(rows.len());
    for row in rows {
        if check_scopes(&authed, || format!("mcp_toolsets:read:{}", row.path)).is_err() {
            continue;
        }
        out.push(McpToolset {
            path: row.path,
            workspace_id: row.workspace_id,
            summary: row.summary,
            instructions: row.instructions,
            scripts: row.scripts,
            flows: row.flows,
            enabled: row.enabled,
            edited_by: row.edited_by,
            email: row.email,
            edited_at: row.edited_at,
            extra_perms: row.extra_perms.0,
        });
    }

    Ok(Json(out))
}

pub async fn fetch_mcp_toolset_for_authed(
    user_db: &UserDB,
    authed: &ApiAuthed,
    w_id: &str,
    path: &str,
) -> Result<McpToolset> {
    let mut tx = user_db.clone().begin(authed).await?;
    let row = sqlx::query!(
        r#"
        SELECT
            path,
            workspace_id,
            summary,
            instructions,
            scripts,
            flows,
            enabled,
            edited_by,
            email,
            edited_at,
            extra_perms as "extra_perms: SqlxJson<HashMap<String, bool>>"
        FROM mcp_toolset
        WHERE workspace_id = $1 AND path = $2
        "#,
        w_id,
        path
    )
    .fetch_optional(&mut *tx)
    .await?;
    tx.commit().await?;

    let row = row.ok_or_else(|| Error::NotFound(format!("MCP toolset `{path}` not found")))?;
    Ok(McpToolset {
        path: row.path,
        workspace_id: row.workspace_id,
        summary: row.summary,
        instructions: row.instructions,
        scripts: row.scripts,
        flows: row.flows,
        enabled: row.enabled,
        edited_by: row.edited_by,
        email: row.email,
        edited_at: row.edited_at,
        extra_perms: row.extra_perms.0,
    })
}

async fn get_mcp_toolset(
    authed: ApiAuthed,
    Extension(user_db): Extension<UserDB>,
    Path((w_id, StripPath(path))): Path<(String, StripPath)>,
) -> JsonResult<McpToolset> {
    check_scopes(&authed, || format!("mcp_toolsets:read:{path}"))?;
    let toolset = fetch_mcp_toolset_for_authed(&user_db, &authed, &w_id, &path).await?;
    Ok(Json(toolset))
}

async fn exists_mcp_toolset(
    authed: ApiAuthed,
    Extension(db): Extension<DB>,
    Path((w_id, StripPath(path))): Path<(String, StripPath)>,
) -> JsonResult<bool> {
    check_scopes(&authed, || format!("mcp_toolsets:read:{path}"))?;
    let exists = sqlx::query_scalar!(
        "SELECT EXISTS(SELECT 1 FROM mcp_toolset WHERE workspace_id = $1 AND path = $2)",
        w_id,
        path
    )
    .fetch_one(&db)
    .await?
    .unwrap_or(false);
    Ok(Json(exists))
}

async fn create_mcp_toolset(
    authed: ApiAuthed,
    Extension(db): Extension<DB>,
    Extension(user_db): Extension<UserDB>,
    Path(w_id): Path<String>,
    Json(req): Json<CreateMcpToolset>,
) -> Result<String> {
    check_proper_path(&req.path)?;
    check_scopes(&authed, || format!("mcp_toolsets:write:{}", req.path))?;
    require_deploy_allowed(&w_id, &authed.username, &authed.groups, authed.is_admin, &db).await?;

    let summary = clean_opt_string(req.summary);
    let instructions = clean_opt_string(req.instructions);
    validate_toolset_patterns(
        &req.scripts,
        &req.flows,
        summary.as_deref(),
        instructions.as_deref(),
    )?;

    let enabled = if workspace_is_fork(&db, &w_id).await? {
        false
    } else {
        req.enabled
    };

    let mut tx = user_db.begin(&authed).await?;
    sqlx::query!(
        r#"
        INSERT INTO mcp_toolset (
            path, workspace_id, summary, instructions, scripts, flows, enabled, edited_by, email
        )
        VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9)
        "#,
        req.path,
        w_id,
        summary,
        instructions,
        &req.scripts,
        &req.flows,
        enabled,
        authed.username,
        authed.email,
    )
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;

    audit_log(
        &db,
        &authed,
        "mcp_toolsets.create",
        ActionKind::Create,
        &w_id,
        Some(&req.path),
        Some(HashMap::from([(
            "enabled",
            if enabled { "true" } else { "false" },
        )])),
    )
    .await?;

    Ok(req.path)
}

async fn update_mcp_toolset(
    authed: ApiAuthed,
    Extension(db): Extension<DB>,
    Extension(user_db): Extension<UserDB>,
    Path((w_id, StripPath(path))): Path<(String, StripPath)>,
    Json(req): Json<UpdateMcpToolset>,
) -> Result<String> {
    let new_path = req.path.unwrap_or_else(|| path.clone());
    check_proper_path(&new_path)?;
    check_scopes(&authed, || format!("mcp_toolsets:write:{path}"))?;
    if new_path != path {
        check_scopes(&authed, || format!("mcp_toolsets:write:{new_path}"))?;
        windmill_api_auth::require_rename_destination_writer(&authed, &new_path, &w_id, &db)
            .await?;
    }
    require_deploy_allowed(&w_id, &authed.username, &authed.groups, authed.is_admin, &db).await?;

    let summary = clean_opt_string(req.summary);
    let instructions = clean_opt_string(req.instructions);
    validate_toolset_patterns(
        &req.scripts,
        &req.flows,
        summary.as_deref(),
        instructions.as_deref(),
    )?;

    let enabled = if workspace_is_fork(&db, &w_id).await? {
        false
    } else {
        req.enabled
    };

    let mut tx = user_db.begin(&authed).await?;
    let res = sqlx::query!(
        r#"
        UPDATE mcp_toolset
        SET
            path = $3,
            summary = $4,
            instructions = $5,
            scripts = $6,
            flows = $7,
            enabled = $8,
            edited_by = $9,
            email = $10,
            edited_at = NOW()
        WHERE workspace_id = $1 AND path = $2
        "#,
        w_id,
        path,
        new_path,
        summary,
        instructions,
        &req.scripts,
        &req.flows,
        enabled,
        authed.username,
        authed.email,
    )
    .execute(&mut *tx)
    .await?;

    if res.rows_affected() == 0 {
        return Err(Error::NotFound(format!("MCP toolset `{path}` not found")));
    }
    tx.commit().await?;

    audit_log(
        &db,
        &authed,
        "mcp_toolsets.update",
        ActionKind::Update,
        &w_id,
        Some(&new_path),
        Some(HashMap::from([
            ("old_path", path.as_str()),
            ("enabled", if enabled { "true" } else { "false" }),
        ])),
    )
    .await?;

    Ok(new_path)
}

async fn set_mcp_toolset_enabled(
    authed: ApiAuthed,
    Extension(db): Extension<DB>,
    Extension(user_db): Extension<UserDB>,
    Path((w_id, StripPath(path))): Path<(String, StripPath)>,
    Json(req): Json<SetMcpToolsetEnabled>,
) -> Result<String> {
    check_scopes(&authed, || format!("mcp_toolsets:write:{path}"))?;
    require_deploy_allowed(&w_id, &authed.username, &authed.groups, authed.is_admin, &db).await?;

    if req.enabled && workspace_is_fork(&db, &w_id).await? {
        return Err(Error::BadRequest(
            "MCP toolsets cannot be enabled in a workspace fork".to_string(),
        ));
    }

    let mut tx = user_db.begin(&authed).await?;
    let res = sqlx::query!(
        r#"
        UPDATE mcp_toolset
        SET enabled = $3, edited_by = $4, email = $5, edited_at = NOW()
        WHERE workspace_id = $1 AND path = $2
        "#,
        w_id,
        path,
        req.enabled,
        authed.username,
        authed.email,
    )
    .execute(&mut *tx)
    .await?;

    if res.rows_affected() == 0 {
        return Err(Error::NotFound(format!("MCP toolset `{path}` not found")));
    }
    tx.commit().await?;

    audit_log(
        &db,
        &authed,
        "mcp_toolsets.update",
        ActionKind::Update,
        &w_id,
        Some(&path),
        Some(HashMap::from([(
            "enabled",
            if req.enabled { "true" } else { "false" },
        )])),
    )
    .await?;

    Ok(path)
}

async fn delete_mcp_toolset(
    authed: ApiAuthed,
    Extension(db): Extension<DB>,
    Extension(user_db): Extension<UserDB>,
    Path((w_id, StripPath(path))): Path<(String, StripPath)>,
) -> Result<String> {
    check_scopes(&authed, || format!("mcp_toolsets:write:{path}"))?;
    require_deploy_allowed(&w_id, &authed.username, &authed.groups, authed.is_admin, &db).await?;

    let mut tx = user_db.begin(&authed).await?;
    let res = sqlx::query!(
        "DELETE FROM mcp_toolset WHERE workspace_id = $1 AND path = $2",
        w_id,
        path
    )
    .execute(&mut *tx)
    .await?;

    if res.rows_affected() == 0 {
        return Err(Error::NotFound(format!("MCP toolset `{path}` not found")));
    }
    tx.commit().await?;

    audit_log(
        &db,
        &authed,
        "mcp_toolsets.delete",
        ActionKind::Delete,
        &w_id,
        Some(&path),
        None,
    )
    .await?;

    Ok(format!("MCP toolset `{path}` deleted"))
}

async fn preview_mcp_toolset_tools(
    authed: ApiAuthed,
    Extension(db): Extension<DB>,
    Extension(user_db): Extension<UserDB>,
    Extension(auth_cache): Extension<Arc<AuthCache>>,
    Path(w_id): Path<String>,
    Json(req): Json<PreviewMcpToolsetTools>,
) -> JsonResult<Vec<super::core::ToolsetEntry>> {
    if req.scripts.is_empty() && req.flows.is_empty() {
        return Ok(Json(Vec::new()));
    }
    validate_toolset_patterns(&req.scripts, &req.flows, None, None)?;
    // Enforce token scopes on the requested script/flow patterns so a token scoped only to
    // `mcp_toolsets:*` cannot enumerate arbitrary workspace runnables via preview.
    for pattern in &req.scripts {
        check_scopes(&authed, || format!("scripts:read:{pattern}"))?;
    }
    for pattern in &req.flows {
        check_scopes(&authed, || format!("flows:read:{pattern}"))?;
    }
    let runner = windmill_mcp::server::Runner::new(super::core::WindmillBackend::new(
        db,
        user_db,
        String::new(),
        auth_cache,
    ));
    let tools = runner
        .selection_runnable_tools(&authed, &w_id, &req.scripts, &req.flows)
        .await
        .map_err(|e| Error::internal_err(e.message.into_owned()))?;
    Ok(Json(tools.tools.into_iter().map(Into::into).collect()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validate_toolset_patterns_checks_rules_and_limits() {
        assert!(validate_toolset_patterns(&[], &[], None, None).is_err());
        assert!(validate_toolset_patterns(
            &["*".to_string()],
            &[],
            Some("Short summary"),
            Some("Be helpful"),
        )
        .is_ok());
        assert!(validate_toolset_patterns(
            &["f/crm/*".to_string(), "u/alice/my_script".to_string()],
            &["g/ops/deploy_flow".to_string()],
            None,
            None,
        )
        .is_ok());
        assert!(validate_toolset_patterns(&["f/crm/check_*".to_string()], &[], None, None).is_err());
        assert!(validate_toolset_patterns(&["invalid_root".to_string()], &[], None, None).is_err());
        assert!(validate_toolset_patterns(
            &["f/crm/*".to_string()],
            &[],
            Some(&"a".repeat(MCP_TOOLSET_SUMMARY_MAX_CHARS + 1)),
            None,
        )
        .is_err());
        assert!(validate_toolset_patterns(
            &["f/crm/*".to_string()],
            &[],
            None,
            Some(&"a".repeat(MCP_ROLE_INSTRUCTIONS_MAX_CHARS + 1)),
        )
        .is_err());
    }
}
