//! What a member's workspace role lets an MCP connection do. See `roles::McpRoleSetting`.

use std::collections::HashMap;

use axum::{extract::Query, Extension, Json};
use serde::{Deserialize, Serialize};
use windmill_api_auth::ApiAuthed;
use windmill_common::{
    db::UserDB,
    error::{Error, JsonResult},
    roles::{self, McpRoleAccess, McpRoleSetting, RoleCapabilities},
    workspaces::{check_deploy_rules, ProtectionRules, RuleCheckResult},
    DB,
};
use windmill_mcp::server::{
    workspace_mcp_url, BackendResult, ErrorData, McpLimit, PathFilter, SessionAccess, WorkspaceInfo,
};

use super::utils::count_items;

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

/// What a connection gets in one workspace, once its member's role and the workspace's rules have
/// narrowed the access it was granted.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum WorkspaceMcpAccess {
    BuildAndRun,
    /// A role that authors no script, flow or app still edits what it may: schedules, triggers,
    /// resources.
    RunAndEdit,
    ReadAndRun,
    ReadOnly,
    Runnables,
    Off,
}

struct MemberAccess {
    access: WorkspaceMcpAccess,
    /// The role's own limit there.
    limit: Option<McpLimit>,
    username: Option<String>,
    /// Admin of the workspace by membership, superadmin rights aside.
    is_admin: bool,
    can_run: bool,
    /// With `RunAndEdit`, what the role edits.
    edits: Vec<&'static str>,
    /// With `BuildAndRun`, what is held back all the same: the kinds the role does not author,
    /// and `deploy` where the deploy rules block the member.
    withheld: Vec<&'static str>,
}

/// What a connection with `access` gets in each workspace, for `list_workspaces`. Community, where
/// no role limits anything, queries nothing and lists none.
pub(super) async fn workspace_accesses(
    db: &DB,
    email: &str,
    workspaces: &[WorkspaceInfo],
    access: SessionAccess,
) -> BackendResult<HashMap<String, String>> {
    if !cfg!(feature = "enterprise") {
        return Ok(HashMap::new());
    }
    let ids = workspaces.iter().map(|w| w.id.clone()).collect();
    Ok(accesses(db, email, ids, access, false)
        .await
        .map_err(|e| ErrorData::internal_error(e.to_string(), None))?
        .into_iter()
        .map(|(id, m)| {
            let text = match m.access {
                WorkspaceMcpAccess::BuildAndRun => "build and run".to_string(),
                WorkspaceMcpAccess::RunAndEdit => {
                    format!("read and run, edit {}", m.edits.join(", "))
                }
                WorkspaceMcpAccess::ReadAndRun => "read and run".to_string(),
                WorkspaceMcpAccess::ReadOnly => "read only".to_string(),
                WorkspaceMcpAccess::Runnables => {
                    format!("scripts and flows as tools, on {}", workspace_mcp_url(&id))
                }
                WorkspaceMcpAccess::Off => "off".to_string(),
            };
            (id, text)
        })
        .collect())
}

/// `super_admin`: the connection carries its owner's superadmin rights. In three queries however many workspaces there are.
async fn accesses(
    db: &DB,
    email: &str,
    ids: Vec<String>,
    access: SessionAccess,
    super_admin: bool,
) -> windmill_common::error::Result<HashMap<String, MemberAccess>> {
    let members = sqlx::query!(
        "SELECT workspace_id, username, is_admin, operator, workspace_role FROM usr
         WHERE email = $1 AND workspace_id = ANY($2) AND disabled = false",
        email,
        &ids
    )
    .fetch_all(db)
    .await?;
    let mut overrides: HashMap<String, Option<roles::RoleOverrides>> = sqlx::query!(
        "SELECT workspace_id, role_overrides FROM workspace_settings
         WHERE workspace_id = ANY($1) AND role_overrides IS NOT NULL",
        &ids
    )
    .fetch_all(db)
    .await?
    .into_iter()
    .map(|r| {
        let overrides = serde_json::from_value(r.role_overrides.unwrap_or_default()).ok();
        (r.workspace_id, overrides)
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
    let deployers_only: Vec<String> = sqlx::query_scalar!(
        "SELECT DISTINCT workspace_id FROM workspace_protection_rule
         WHERE workspace_id = ANY($1) AND rules & $2 <> 0",
        &ids,
        ProtectionRules::RESTRICT_DEPLOY_TO_DEPLOYERS.bits()
    )
    .fetch_all(db)
    .await?;
    let instance = roles::instance_roles(db).await?;

    let mut out = HashMap::with_capacity(ids.len());
    for id in ids {
        let mut session = access;
        let mut builds = true;
        let mut limit = None;
        let mut edits = vec![];
        let mut withheld = vec![];
        let member = members.iter().find(|m| m.workspace_id == id);
        if let Some(m) = member {
            // Roles that cannot be read refuse every call there, as `caller_mcp_limit` does.
            let roles = overrides
                .remove(&id)
                .unwrap_or_else(|| Some(Default::default()))
                .and_then(|o| roles::effective_roles(&instance, &o).ok());
            let name = roles::resolve_role_name(m.workspace_role.clone(), m.operator);
            let role = roles.iter().flatten().find(|r| r.name == name);
            limit = match (&roles, role) {
                (Some(_), Some(role)) => role.mcp_limit().and_then(limit_of),
                (Some(roles), None) => roles
                    .iter()
                    .any(|r| r.mcp_limit().is_some())
                    .then_some(McpLimit::Off),
                (None, _) => cfg!(feature = "enterprise").then_some(McpLimit::Off),
            };
            if !m.is_admin && !super_admin {
                let caps = role.map_or(RoleCapabilities::NONE, |r| r.capabilities);
                if !caps.run {
                    session = SessionAccess::ReadOnly;
                }
                builds = caps.is_author();
                if !caps.code {
                    withheld.push("scripts");
                }
                if caps.flows == roles::AuthorLevel::None {
                    withheld.push("flows");
                }
                if caps.apps == roles::AuthorLevel::None {
                    withheld.push("apps");
                }
                // Folder rights, not the role, gate these two.
                edits.extend(["resources", "variables"]);
                if caps.manage_schedules {
                    edits.push("schedules");
                }
                if caps.manage_triggers {
                    edits.push("triggers");
                }
            }
        }
        if locked.contains(&id) {
            session = session.min(SessionAccess::ReadAndRun);
        }
        let can_run = session != SessionAccess::ReadOnly;
        let session = match limit {
            Some(McpLimit::ReadAndRun) => session.min(SessionAccess::ReadAndRun),
            Some(McpLimit::ReadOnly) => SessionAccess::ReadOnly,
            _ => session,
        };
        let access = match (&limit, session) {
            (Some(McpLimit::Off), _) => WorkspaceMcpAccess::Off,
            (Some(McpLimit::Runnables { .. }), _) => WorkspaceMcpAccess::Runnables,
            (_, SessionAccess::ReadOnly) => WorkspaceMcpAccess::ReadOnly,
            (_, SessionAccess::ReadAndRun) => WorkspaceMcpAccess::ReadAndRun,
            (_, SessionAccess::Full) if !builds => WorkspaceMcpAccess::RunAndEdit,
            (_, SessionAccess::Full) => WorkspaceMcpAccess::BuildAndRun,
        };
        // Checked per member, only where a rule keeps deploying to deployers.
        if let Some(m) = member
            .filter(|_| access == WorkspaceMcpAccess::BuildAndRun && deployers_only.contains(&id))
        {
            let groups =
                windmill_common::auth::get_groups_for_user(&id, &m.username, email, db).await?;
            if matches!(
                check_deploy_rules(&id, &m.username, &groups, m.is_admin || super_admin, db)
                    .await?,
                RuleCheckResult::Blocked(_)
            ) {
                withheld.push("deploy");
            }
        }
        if access != WorkspaceMcpAccess::BuildAndRun {
            withheld.clear();
        }
        let username = member.map(|m| m.username.clone());
        let is_admin = member.is_some_and(|m| m.is_admin);
        out.insert(
            id,
            MemberAccess { access, limit, username, is_admin, can_run, edits, withheld },
        );
    }
    Ok(out)
}

#[derive(Serialize)]
pub struct WorkspaceAccessEntry {
    id: String,
    name: String,
    access: WorkspaceMcpAccess,
    /// Whether the caller's role sets the access there, rather than only narrowing it.
    limited: bool,
    /// With `runnables`, how many scripts and flows the caller would be offered.
    #[serde(skip_serializing_if = "Option::is_none")]
    runnables: Option<usize>,
    /// With `run_and_edit`, the kinds the caller's role edits.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    edits: Vec<&'static str>,
    /// With `build_and_run`, what is held back all the same: `scripts`, `flows`, `apps` the role
    /// does not author, and `deploy` where the deploy rules block the caller.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    withheld: Vec<&'static str>,
}

#[derive(Deserialize)]
pub struct WorkspaceAccessQuery {
    /// As a connection carrying the caller's superadmin rights: every workspace of the instance.
    #[serde(default)]
    super_admin: bool,
    #[serde(default)]
    with_counts: bool,
}

/// GET /api/mcp/gateway/oauth/server/workspace_access: what an MCP connection gets in each
/// workspace the caller is a member of, for the consent page to show.
pub async fn list_workspace_access(
    Extension(db): Extension<DB>,
    Extension(user_db): Extension<UserDB>,
    authed: ApiAuthed,
    Query(query): Query<WorkspaceAccessQuery>,
) -> JsonResult<Vec<WorkspaceAccessEntry>> {
    // A token confined to some workspaces or routes must not learn of its owner's other ones.
    if authed
        .scopes
        .as_deref()
        .is_some_and(|s| s.iter().any(|x| !x.starts_with("if_jobs:filter_tags:")))
    {
        return Err(Error::NotAuthorized(
            "A scope-restricted token cannot list its owner's workspaces".to_string(),
        ));
    }
    if query.super_admin {
        windmill_api_auth::require_super_admin(&db, &authed).await?;
    }
    let workspaces = sqlx::query!(
        "SELECT id, name FROM workspace
         WHERE deleted = false AND ($2 OR EXISTS (
             SELECT 1 FROM usr WHERE workspace_id = workspace.id AND email = $1 AND disabled = false
         ))
         ORDER BY name",
        authed.email,
        query.super_admin
    )
    .fetch_all(&db)
    .await?;
    let ids = workspaces.iter().map(|w| w.id.clone()).collect();
    let found = accesses(
        &db,
        &authed.email,
        ids,
        SessionAccess::Full,
        query.super_admin,
    )
    .await?;
    let mut out = Vec::with_capacity(workspaces.len());
    for w in workspaces {
        let Some(member) = found.get(&w.id) else {
            continue;
        };
        let runnables = match (&member.limit, &member.username) {
            // A role that cannot run is offered none of them.
            (Some(McpLimit::Runnables { .. }), _) if !member.can_run => Some(0),
            (Some(McpLimit::Runnables { scripts, flows }), Some(_)) if query.with_counts => {
                count_runnables(
                    &db,
                    &user_db,
                    &authed,
                    member,
                    &w.id,
                    query.super_admin,
                    scripts,
                    flows,
                )
                .await
                .ok()
            }
            _ => None,
        };
        out.push(WorkspaceAccessEntry {
            access: member.access,
            limited: member.limit.is_some(),
            runnables,
            edits: if member.access == WorkspaceMcpAccess::RunAndEdit {
                member.edits.clone()
            } else {
                vec![]
            },
            withheld: member.withheld.clone(),
            id: w.id,
            name: w.name,
        });
    }
    Ok(Json(out))
}

#[derive(Deserialize)]
pub struct RunnableToolsQuery {
    workspace_id: String,
    /// As a connection carrying the caller's superadmin rights.
    #[serde(default)]
    super_admin: bool,
}

/// The caller as a member of `w_id`, holding there only what the credential carries, as a
/// workspace URL's authentication would: admin where the member is one and the credential carries
/// admin rights, or where the owner is a superadmin and it carries those (and `super_admin` asks).
/// Rebuilt from the account alone, an admin identity would read past row-level security what the
/// credential cannot.
async fn member_identity(
    db: &DB,
    authed: &ApiAuthed,
    member: &MemberAccess,
    w_id: &str,
    super_admin: bool,
) -> windmill_common::error::Result<ApiAuthed> {
    let username = member.username.as_deref().unwrap_or_default();
    let mut there: ApiAuthed = windmill_common::auth::fetch_authed_from_permissioned_as(
        &format!("u/{username}"),
        &authed.email,
        w_id,
        db,
    )
    .await?
    .into();
    let carries_super_admin = super_admin
        && !authed.super_admin_withheld
        && windmill_common::auth::is_super_admin_email(db, &authed.email).await?;
    there.is_admin = (member.is_admin && !authed.admin_withheld) || carries_super_admin;
    Ok(there)
}

/// GET /api/mcp/gateway/oauth/server/runnable_tools: the scripts and flows a sign-in bound to a
/// workspace would list where the caller's role offers them as tools, with their arguments.
pub async fn list_runnable_tools(
    Extension(db): Extension<DB>,
    Extension(user_db): Extension<UserDB>,
    Extension(auth_cache): Extension<std::sync::Arc<crate::auth::AuthCache>>,
    authed: ApiAuthed,
    Query(query): Query<RunnableToolsQuery>,
) -> JsonResult<Vec<super::core::ToolsetEntry>> {
    if authed
        .scopes
        .as_deref()
        .is_some_and(|s| s.iter().any(|x| !x.starts_with("if_jobs:filter_tags:")))
    {
        return Err(Error::NotAuthorized(
            "A scope-restricted token cannot list its owner's tools".to_string(),
        ));
    }
    let w_id = query.workspace_id;
    let member = accesses(
        &db,
        &authed.email,
        vec![w_id.clone()],
        SessionAccess::Full,
        false,
    )
    .await?
    .remove(&w_id)
    .filter(|m| m.username.is_some())
    .ok_or_else(|| Error::NotFound(format!("You are not a member of '{w_id}'")))?;
    // Listing reads the database only, so no internal URL is needed.
    let runner = windmill_mcp::server::Runner::new(super::core::WindmillBackend::new(
        db.clone(),
        user_db,
        String::new(),
        auth_cache,
    ));
    let there = member_identity(&db, &authed, &member, &w_id, query.super_admin).await?;
    let tools = runner
        .role_runnable_tools(&there, &w_id)
        .await
        .map_err(|e| Error::internal_err(e.message.into_owned()))?;
    Ok(Json(tools.tools.into_iter().map(Into::into).collect()))
}

async fn count_runnables(
    db: &DB,
    user_db: &UserDB,
    authed: &ApiAuthed,
    member: &MemberAccess,
    w_id: &str,
    super_admin: bool,
    scripts: &[String],
    flows: &[String],
) -> windmill_common::error::Result<usize> {
    let there = member_identity(db, authed, member, w_id, super_admin).await?;
    let mut count = 0;
    for (kind, patterns) in [("script", scripts), ("flow", flows)] {
        let filter = Some(PathFilter::Patterns(patterns));
        count += count_items(user_db, &there, w_id, kind, filter)
            .await
            .map_err(|e| Error::internal_err(e.message.into_owned()))?;
    }
    Ok(count)
}
