//! MCP Backend trait definitions
//!
//! This module defines the traits that must be implemented by the backend
//! (typically windmill-api) to provide the actual functionality for the MCP server.

use async_trait::async_trait;
use rmcp::model::{CallToolResult, Tool};
use rmcp::ErrorData;
use serde_json::Value;
use std::collections::HashMap;

use crate::common::scope::McpLimit;
use crate::common::types::{
    FlowInfo, HubScriptInfo, McpToken, ResourceInfo, ResourceType, SchemaType, ScriptInfo,
    WorkspaceInfo,
};
use crate::server::endpoints::EndpointTool;

/// Result type for backend operations using rmcp's ErrorData directly
pub type BackendResult<T> = Result<T, ErrorData>;

/// How a script or flow run by a tool ended.
pub enum RunOutcome {
    Success(Value),
    /// The job ran and failed. `result` is the job's result, its error object included.
    Failed {
        job_id: String,
        run_url: String,
        result: Value,
    },
}

/// What a v2 token may do: read, read and run deployed scripts, flows and agents
/// (`mcp:read_run`), or everything its owner can.
/// Ordered, narrowest first.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum SessionAccess {
    ReadOnly,
    ReadAndRun,
    Full,
}

/// What the backend needs about the HTTP request a tool call arrived on, in order
/// to hand a runnable the headers of the call that triggered it.
pub struct McpRequest<'a> {
    pub headers: &'a http::HeaderMap,
    /// The MCP tool name the caller invoked, reported to preprocessors.
    pub tool_name: &'a str,
}

/// How a script/flow listing is narrowed by path at the SQL layer, *before* the
/// `ITEMS_FETCH_MAX_LIMIT` cap applies.
///
/// This must be pushed into the query, not applied in Rust after the fetch: the
/// listing is capped to the newest N rows, so a granular token whose in-scope
/// items are not among those N would have them truncated away before any Rust
/// filter ran (returning zero tools even though the items exist).
#[derive(Debug, Clone, Copy)]
pub enum PathFilter<'a> {
    /// Raw `LIKE '{prefix}%'` prefix — used to resolve a hashed tool name back to
    /// its full path.
    Prefix(&'a str),
    /// MCP scope patterns (`*`, an exact path, or an `x/*` subtree). Mirrors
    /// `is_resource_allowed`: a `*` pattern matches everything, an empty list
    /// matches nothing.
    Patterns(&'a [String]),
    /// Paths whose last segment is one of these — the candidates a short tool name
    /// can resolve to.
    LastSegment(&'a [String]),
}

/// Authentication context required by the MCP server
pub trait McpAuth: Send + Sync + Clone + 'static {
    /// Get the username
    fn username(&self) -> &str;
    /// Get the email
    fn email(&self) -> &str;
    /// Check if user is admin
    fn is_admin(&self) -> bool;
    /// Check if user is operator
    fn is_operator(&self) -> bool;
    /// Get user's groups
    fn groups(&self) -> &[String];
    /// Get user's folders as (name, can_write, is_owner)
    fn folders(&self) -> &[(String, bool, bool)];
    /// Get token scopes
    fn scopes(&self) -> Option<&[String]>;

    /// True if the token was created with the `read_only` flag.
    /// When set, write-capable tools must be hidden from `list_tools` and
    /// rejected by `call_tool`. Defaults to false so existing impls compile.
    fn read_only(&self) -> bool {
        false
    }

    /// Check if the user has an MCP scope
    fn has_mcp_scope(&self) -> bool {
        self.scopes()
            .map(|s| s.iter().any(|scope| scope.starts_with("mcp:")))
            .unwrap_or(false)
    }
}

/// The core backend trait that windmill-api implements
///
/// This trait abstracts the windmill-api specific operations needed by the MCP server.
/// By implementing this trait, windmill-api can inject its database access, job execution,
/// and other functionality without windmill-mcp needing to depend on windmill-api directly.
#[async_trait]
pub trait McpBackend: Send + Sync + Clone + 'static {
    /// The authentication context type
    type Auth: McpAuth;

    /// Called once a tool call in a workspace has an outcome: `refusal` is the error the
    /// caller receives, `None` when it succeeded.
    async fn after_tool_call(
        &self,
        _auth: &Self::Auth,
        _workspace_id: &str,
        _tool: &str,
        _refusal: Option<&str>,
    ) {
    }

    /// Whether the caller's role may start runs in the workspace: the same check
    /// `run_script` and `run_flow` refuse on, so the listing offers no tool that always fails.
    async fn can_run(&self, auth: &Self::Auth, workspace_id: &str) -> BackendResult<bool>;

    // ─────────────────────────────────────────────────────────────────
    // Listing Operations
    // ─────────────────────────────────────────────────────────────────

    /// List scripts, optionally filtered to favorites only and/or by path
    async fn list_scripts(
        &self,
        auth: &Self::Auth,
        workspace_id: &str,
        favorites_only: bool,
        path_filter: Option<PathFilter<'_>>,
    ) -> BackendResult<Vec<ScriptInfo>>;

    /// List flows, optionally filtered to favorites only and/or by path
    async fn list_flows(
        &self,
        auth: &Self::Auth,
        workspace_id: &str,
        favorites_only: bool,
        path_filter: Option<PathFilter<'_>>,
    ) -> BackendResult<Vec<FlowInfo>>;

    /// Every path of `item_type` ("script" or "flow") the listing would include, with
    /// no fetch cap: tool names are disambiguated against all of them, not only the
    /// items that make it into the capped listing.
    async fn list_runnable_paths(
        &self,
        auth: &Self::Auth,
        workspace_id: &str,
        item_type: &str,
        favorites_only: bool,
        path_filter: Option<PathFilter<'_>>,
    ) -> BackendResult<Vec<String>>;

    /// List resource types in workspace
    async fn list_resource_types(
        &self,
        auth: &Self::Auth,
        workspace_id: &str,
    ) -> BackendResult<Vec<ResourceType>>;

    /// List resources of a specific type
    async fn list_resources(
        &self,
        auth: &Self::Auth,
        workspace_id: &str,
        resource_type: &str,
    ) -> BackendResult<Vec<ResourceInfo>>;

    /// List hub scripts, optionally filtered by app integrations
    async fn list_hub_scripts(&self, app_filter: Option<&str>)
        -> BackendResult<Vec<HubScriptInfo>>;

    // ─────────────────────────────────────────────────────────────────
    // Schema Operations
    // ─────────────────────────────────────────────────────────────────

    /// Get schema for a script or flow
    async fn get_item_schema(
        &self,
        auth: &Self::Auth,
        workspace_id: &str,
        path: &str,
        item_type: &str,
    ) -> BackendResult<Option<SchemaType>>;

    /// Get schema for a hub script
    async fn get_hub_script_schema(&self, path: &str) -> BackendResult<Option<SchemaType>>;

    // ─────────────────────────────────────────────────────────────────
    // Schema Transformation (requires DB access for resources)
    // ─────────────────────────────────────────────────────────────────

    /// Transform schema for resources by enriching with available resource information.
    /// The resources_cache should be pre-populated with all needed resource types.
    fn transform_schema_for_resources(
        &self,
        schema: &SchemaType,
        resources_cache: &HashMap<String, Vec<ResourceInfo>>,
        resources_types: &[ResourceType],
    ) -> SchemaType;

    // ─────────────────────────────────────────────────────────────────
    // Execution Operations
    // ─────────────────────────────────────────────────────────────────

    /// Run a script and wait for result
    async fn run_script(
        &self,
        auth: &Self::Auth,
        workspace_id: &str,
        path: &str,
        args: Value,
        request: &McpRequest<'_>,
    ) -> BackendResult<RunOutcome>;

    /// Run a flow and wait for result
    async fn run_flow(
        &self,
        auth: &Self::Auth,
        workspace_id: &str,
        path: &str,
        args: Value,
        request: &McpRequest<'_>,
    ) -> BackendResult<RunOutcome>;

    /// Call an endpoint tool (generated API endpoint)
    async fn call_endpoint(
        &self,
        auth: &Self::Auth,
        workspace_id: &str,
        endpoint_tool: &EndpointTool,
        args: Value,
    ) -> BackendResult<Value>;

    // ─────────────────────────────────────────────────────────────────
    // Multi-workspace support
    // ─────────────────────────────────────────────────────────────────

    /// List the workspaces the caller (identified by `auth`) can access. Used by
    /// the `list_workspaces` tool exposed in multi-workspace mode.
    async fn list_accessible_workspaces(
        &self,
        auth: &Self::Auth,
    ) -> BackendResult<Vec<WorkspaceInfo>>;

    /// Resolve a workspace-specific auth for `workspace_id` from the raw bearer
    /// `token`. Returns an error if the token's owner is not a member of the
    /// workspace. Used in multi-workspace mode to authorize per-workspace tool
    /// calls (the base auth carries no workspace-specific permissions).
    async fn resolve_workspace_auth(
        &self,
        token: &McpToken,
        workspace_id: &str,
    ) -> BackendResult<Self::Auth>;

    /// An opaque value that changes whenever the workspace's live scripts or flows are
    /// added, removed, moved or redeployed, compared across polls to detect tool-list
    /// changes.
    async fn runnable_list_fingerprint(&self, workspace_id: &str) -> BackendResult<String>;

    // ─────────────────────────────────────────────────────────────────
    // Endpoint Tools
    // ─────────────────────────────────────────────────────────────────

    /// Get all available endpoint tools
    fn all_endpoint_tools(&self) -> Vec<EndpointTool>;

    // ─────────────────────────────────────────────────────────────────
    // Workspace server (`SessionRunner`): the AI-session toolset
    // ─────────────────────────────────────────────────────────────────

    /// The limit the caller's role sets on MCP in `workspace_id`, `None` when it sets none. `auth`
    /// is the caller's in that workspace. An error must refuse: the limit is unknown.
    async fn mcp_limit(
        &self,
        auth: &Self::Auth,
        workspace_id: &str,
    ) -> BackendResult<Option<McpLimit>>;

    /// What a connection with this access gets in each workspace, by id, for `list_workspaces`.
    /// A workspace left out says nothing.
    async fn workspace_accesses(
        &self,
        auth: &Self::Auth,
        workspaces: &[WorkspaceInfo],
        access: SessionAccess,
    ) -> BackendResult<HashMap<String, String>>;

    /// The toolset a connection lists: the highest access any of `workspaces` gives one granted
    /// `access`, reckoned as `workspace_accesses` is; `None` when none of them serves the session
    /// toolset. A workspace giving less refuses per call what it does not allow.
    async fn listed_access(
        &self,
        auth: &Self::Auth,
        workspaces: &[WorkspaceInfo],
        access: SessionAccess,
    ) -> BackendResult<Option<SessionAccess>>;

    /// The instructions a client reaching one workspace receives on connecting, built for
    /// this user and what the token lets them do.
    async fn session_instructions(
        &self,
        auth: &Self::Auth,
        workspace_id: &str,
        access: SessionAccess,
    ) -> BackendResult<String>;

    /// The instructions for a client reaching several workspaces: what holds in all of them.
    fn generic_session_instructions(&self, access: SessionAccess) -> String;

    /// What `generic_session_instructions` leaves out, for one workspace.
    async fn workspace_context(
        &self,
        auth: &Self::Auth,
        workspace_id: &str,
        access: SessionAccess,
    ) -> BackendResult<String>;

    /// The tools a token with this access is offered.
    fn session_tools(&self, access: SessionAccess) -> Vec<Tool>;

    /// The MCP Apps views (`ui://` HTML) session tools render their results in, as
    /// `(uri, html)`.
    fn session_views(&self) -> &'static [(&'static str, &'static str)];

    async fn call_session_tool(
        &self,
        auth: &Self::Auth,
        workspace_id: &str,
        name: &str,
        args: Value,
        access: SessionAccess,
        origin: Option<&str>,
    ) -> BackendResult<CallToolResult>;
}
