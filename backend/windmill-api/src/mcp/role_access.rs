//! What a member's workspace role lets an MCP connection do. See `roles::McpRoleSetting`.

use std::collections::HashMap;

use windmill_api_auth::ApiAuthed;
use windmill_common::{
    roles::{self, McpRoleAccess, McpRoleSetting, RoleCapabilities},
    workspaces::ProtectionRules,
    DB,
};
use windmill_mcp::server::{BackendResult, ErrorData, McpLimit, SessionAccess, WorkspaceInfo};

fn limit_of(setting: &McpRoleSetting) -> Option<McpLimit> {
    match setting.access {
        McpRoleAccess::FollowRole => None,
        McpRoleAccess::ReadRun => Some(McpLimit::ReadAndRun),
        McpRoleAccess::ReadOnly => Some(McpLimit::ReadOnly),
        McpRoleAccess::Runnables => Some(McpLimit::Runnables {
            scripts: setting.scripts.clone(),
            flows: setting.flows.clone(),
        }),
        McpRoleAccess::Off => Some(McpLimit::Off),
    }
}

/// Refuses on an error, unlike `can_run`: an unread limit is one the admin still relies on.
pub(super) async fn mcp_limit(
    db: &DB,
    authed: &ApiAuthed,
    workspace_id: &str,
) -> BackendResult<Option<McpLimit>> {
    roles::caller_mcp_limit(db, workspace_id, authed)
        .await
        .map(|s| s.as_ref().and_then(limit_of))
        .map_err(|e| {
            tracing::error!("reading the MCP access of a role in {workspace_id}: {e:#}");
            ErrorData::internal_error(
                format!(
                    "The MCP access of your role in '{workspace_id}' could not be read. Try again."
                ),
                None,
            )
        })
}

/// What a connection with `access` gets in each workspace, in three queries however many there
/// are. Community, where no role limits anything, queries nothing and lists none.
pub(super) async fn workspace_accesses(
    db: &DB,
    email: &str,
    workspaces: &[WorkspaceInfo],
    access: SessionAccess,
) -> BackendResult<HashMap<String, &'static str>> {
    if !cfg!(feature = "enterprise") {
        return Ok(HashMap::new());
    }
    accesses(db, email, workspaces, access)
        .await
        .map_err(|e| ErrorData::internal_error(e.to_string(), None))
}

async fn accesses(
    db: &DB,
    email: &str,
    workspaces: &[WorkspaceInfo],
    access: SessionAccess,
) -> windmill_common::error::Result<HashMap<String, &'static str>> {
    let ids: Vec<String> = workspaces.iter().map(|w| w.id.clone()).collect();
    let members = sqlx::query!(
        "SELECT workspace_id, is_admin, operator, workspace_role FROM usr
         WHERE email = $1 AND workspace_id = ANY($2) AND disabled = false",
        email,
        &ids
    )
    .fetch_all(db)
    .await?;
    let mut overrides: HashMap<String, roles::RoleOverrides> = sqlx::query!(
        "SELECT workspace_id, role_overrides FROM workspace_settings
         WHERE workspace_id = ANY($1) AND role_overrides IS NOT NULL",
        &ids
    )
    .fetch_all(db)
    .await?
    .into_iter()
    .filter_map(|r| {
        Some((
            r.workspace_id,
            serde_json::from_value(r.role_overrides?).ok()?,
        ))
    })
    .collect();
    let locked: Vec<String> = sqlx::query_scalar!(
        "SELECT DISTINCT workspace_id FROM workspace_protection_rule
         WHERE workspace_id = ANY($1) AND rules & $2 <> 0",
        &ids,
        ProtectionRules::DISABLE_DIRECT_DEPLOYMENT.bits()
    )
    .fetch_all(db)
    .await?;
    let instance = roles::instance_roles(db).await?;

    let mut out = HashMap::with_capacity(ids.len());
    for id in ids {
        let mut access = access;
        let mut builds = true;
        if let Some(m) = members.iter().find(|m| m.workspace_id == id) {
            let roles =
                roles::effective_roles(&instance, &overrides.remove(&id).unwrap_or_default())?;
            let name = roles::resolve_role_name(m.workspace_role.clone(), m.operator);
            let role = roles.iter().find(|r| r.name == name);
            let limited = roles.iter().any(|r| r.mcp_limit().is_some());
            let limit = match role {
                Some(role) => role.mcp_limit().and_then(limit_of),
                None => limited.then_some(McpLimit::Off),
            };
            match limit {
                None => {}
                Some(McpLimit::ReadAndRun) => access = access.min(SessionAccess::ReadAndRun),
                Some(McpLimit::ReadOnly) => access = SessionAccess::ReadOnly,
                Some(McpLimit::Runnables { .. }) => {
                    out.insert(
                        id,
                        "scripts and flows as tools, on this workspace's own MCP URL",
                    );
                    continue;
                }
                Some(McpLimit::Off) => {
                    out.insert(id, "off");
                    continue;
                }
            }
            if !m.is_admin {
                let caps = role.map_or(RoleCapabilities::NONE, |r| r.capabilities);
                if !caps.run {
                    access = SessionAccess::ReadOnly;
                }
                builds = caps.is_author();
            }
        }
        if access == SessionAccess::Full && (!builds || locked.contains(&id)) {
            access = SessionAccess::ReadAndRun;
        }
        out.insert(
            id,
            match access {
                SessionAccess::ReadOnly => "read only",
                SessionAccess::ReadAndRun => "read and run",
                SessionAccess::Full => "build and run",
            },
        );
    }
    Ok(out)
}
