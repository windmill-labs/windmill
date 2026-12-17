use anyhow::Context;
use serde_json::value::RawValue;
use sqlx::types::Json;
use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
};
use uuid::Uuid;
use windmill_ai::types::*;
#[cfg(feature = "mcp")]
use windmill_common::client::AuthedClient;
use windmill_common::flows::FlowModuleValue;
use windmill_common::{
    db::DB,
    error::Error,
    flow_conversations::{add_message_to_conversation_tx, MessageExtras, MessageType},
    flow_status::{AgentAction, FlowStatus},
    flows::{InputTransform, Step},
    jobs::JobKind,
    scripts::{ScriptHash, ScriptLang},
    worker::to_raw_value,
};
#[cfg(feature = "mcp")]
use windmill_mcp::{McpClient, McpResource, McpTool};
use windmill_queue::{flow_status::get_step_of_flow_status, MiniPulledJob};

use crate::parse_sig_of_lang;

pub async fn parse_raw_script_schema(
    content: &str,
    language: &ScriptLang,
) -> Result<Box<RawValue>, Error> {
    let main_arg_signature = parse_sig_of_lang(content, Some(&language), None).await?
        .ok_or_else(|| Error::BadConfig(format!(
            "Cannot parse signature for language {:?}. The language parser may not be enabled in this build.",
            language
        )))?;

    let schema = OpenAPISchema {
        r#type: Some(SchemaType::default()),
        properties: Some(
            main_arg_signature
                .args
                .iter()
                .map(|arg| {
                    let name = arg.name.clone();
                    let typ = OpenAPISchema::from_typ(&arg.typ);
                    (name, Box::new(typ))
                })
                .collect(),
        ),
        required: Some(
            main_arg_signature
                .args
                .iter()
                .map(|arg| arg.name.clone())
                .collect(),
        ),
        ..Default::default()
    };

    Ok(to_raw_value(&schema))
}

/// A tool's input schema always as a top-level object schema. A script deployed through
/// the API, or an MCP server, may give one without `type`, and Anthropic refuses the
/// whole request when any tool's input schema lacks it.
fn ensure_object_tool_schema(schema: &mut serde_json::Value) {
    match schema.as_object_mut() {
        Some(obj) => {
            if !obj.get("type").is_some_and(|t| !t.is_null()) {
                obj.insert("type".to_string(), "object".into());
            }
        }
        None => *schema = serde_json::json!({ "type": "object", "properties": {} }),
    }
}

/// Filters out properties from a JSON schema that have completed input transforms.
/// This allows AI agents to only see and fill parameters that don't have user-configured values.
pub fn filter_schema_by_input_transforms(
    schema: Box<RawValue>,
    input_transforms: &HashMap<String, InputTransform>,
) -> Result<Box<RawValue>, Error> {
    // Parse the schema JSON
    let mut schema_value: serde_json::Value = serde_json::from_str(schema.get())
        .context("Failed to parse schema JSON")
        .map_err(|e| Error::ExecutionErr(e.to_string()))?;
    ensure_object_tool_schema(&mut schema_value);

    // Collect keys to remove (parameters with completed input transforms)
    let keys_to_remove: HashSet<String> = input_transforms
        .iter()
        .filter_map(|(key, transform)| {
            let is_completed = transform.is_completed();
            if is_completed {
                Some(key.clone())
            } else {
                None
            }
        })
        .collect();

    if !keys_to_remove.is_empty() {
        // Remove completed parameters from properties
        if let Some(properties) = schema_value
            .get_mut("properties")
            .and_then(|p| p.as_object_mut())
        {
            // `remove` swaps the last entry into the freed slot, so removing in set order
            // would leave the survivors in a different order on every run.
            properties.retain(|key, _| !keys_to_remove.contains(key));
        }

        // Also remove from required array
        if let Some(required) = schema_value
            .get_mut("required")
            .and_then(|r| r.as_array_mut())
        {
            required.retain(|item| {
                if let Some(key) = item.as_str() {
                    !keys_to_remove.contains(key)
                } else {
                    true
                }
            });
        }
    }

    // Convert back to RawValue
    Ok(to_raw_value(&schema_value))
}

#[derive(Clone)]
pub struct FlowJobRunnableIdAndRawFlow {
    pub runnable_id: Option<ScriptHash>,
    pub raw_flow: Option<sqlx::types::Json<Box<RawValue>>>,
    pub kind: JobKind,
    pub parent_job: Option<Uuid>,
    pub flow_step_id: Option<String>,
}

pub async fn get_flow_job_runnable_and_raw_flow(
    db: &DB,
    job_id: &uuid::Uuid,
) -> windmill_common::error::Result<FlowJobRunnableIdAndRawFlow> {
    let job = sqlx::query_as!(
        FlowJobRunnableIdAndRawFlow,
        "SELECT runnable_id as \"runnable_id: ScriptHash\", raw_flow as \"raw_flow: _\", kind as \"kind: _\", parent_job, flow_step_id FROM v2_job WHERE id = $1",
        job_id
    )
    .fetch_one(db)
    .await?;
    Ok(job)
}

#[derive(Debug, Clone, Default)]
pub struct FlowContext {
    /// `flow_input` of the flow running the step.
    pub flow_inputs: Option<HashMap<String, Box<RawValue>>>,
    /// Status of the flow running the step, which `results.<step>` and the previous result read.
    pub step_flow_status: Option<FlowStatus>,
    /// Status of the root run, which holds the chat settings and the run's memory id.
    pub run_status: Option<FlowStatus>,
    /// Path of the flow the run started from, which scopes a string memory id.
    pub flow_path: Option<String>,
    /// The root run, whose user state `flow_user_state` reads.
    pub root_job_id: Option<Uuid>,
}

/// Read the context an agent step evaluates its tools in. `flow_input` and `results` are those of
/// `flow_job_id`, the flow the agent is a step of, as for any other step: inside a subflow that is
/// not the root run. Chat and memory belong to the whole run.
///
/// The root is resolved from the flow job, as `get_root_job_id` does: a nested agent's own
/// `root_job` names the agent calling it, which has no status row.
pub async fn get_flow_context(db: &DB, job: &MiniPulledJob, flow_job_id: &Uuid) -> FlowContext {
    match sqlx::query!(
        r#"
        SELECT
            f.args as "args: Json<HashMap<String, Box<RawValue>>>",
            fs.flow_status as "step_flow_status: Json<FlowStatus>",
            rs.flow_status as "run_status: Json<FlowStatus>",
            r.runnable_path,
            r.id as root_job_id
        FROM v2_job f
        LEFT JOIN v2_job_status fs ON fs.id = f.id
        INNER JOIN v2_job r
            ON r.id = COALESCE(f.root_job, f.flow_innermost_root_job, f.parent_job, f.id)
        LEFT JOIN v2_job_status rs ON rs.id = r.id
        WHERE f.id = $1
        "#,
        flow_job_id
    )
    .fetch_optional(db)
    .await
    {
        Ok(Some(row)) => FlowContext {
            flow_inputs: row.args.map(|j| j.0),
            step_flow_status: row.step_flow_status.map(|j| j.0),
            run_status: row.run_status.map(|j| j.0),
            flow_path: row.runnable_path,
            root_job_id: Some(row.root_job_id),
        },
        Ok(None) => {
            tracing::warn!(
                "No flow context found for flow job {} (agent job {}), returning default",
                flow_job_id,
                job.id
            );
            FlowContext::default()
        }
        Err(e) => {
            tracing::error!("Failed to get flow context for job {}: {}", job.id, e);
            FlowContext::default()
        }
    }
}

// Add message to conversation
pub async fn add_message_to_conversation(
    db: &DB,
    conversation_id: &Uuid,
    job_id: Option<Uuid>,
    turn_job_id: Uuid,
    message_content: &str,
    message_type: MessageType,
    step_name: &Option<String>,
    success: bool,
    extras: Option<&MessageExtras>,
) -> Result<(), Error> {
    let mut tx = db.begin().await?;
    add_message_to_conversation_tx(
        &mut tx,
        *conversation_id,
        job_id,
        turn_job_id,
        &message_content,
        message_type,
        step_name.as_deref(),
        success,
        extras,
    )
    .await?;
    tx.commit().await?;
    Ok(())
}

/// Find a unique tool name for structured output tool to avoid collisions with user-provided tools
pub fn find_unique_tool_name(base_name: &str, existing_tools: Option<&[ToolDef]>) -> String {
    let Some(tools) = existing_tools else {
        return base_name.to_string();
    };

    if !tools.iter().any(|t| t.function.name == base_name) {
        return base_name.to_string();
    }

    for i in 1..100 {
        let candidate = format!("{}_{}", base_name, i);
        if !tools.iter().any(|t| t.function.name == candidate) {
            return candidate;
        }
    }

    // Fallback with process id if somehow we can't find a unique name
    format!("{}_{}_fallback", base_name, std::process::id())
}

pub async fn update_flow_status_module_with_actions(
    db: &DB,
    parent_job: &Uuid,
    actions: &[AgentAction],
) -> Result<(), Error> {
    let step = get_step_of_flow_status(db, parent_job.to_owned()).await?;
    match step {
        Step::Step { idx: step, .. } => {
            sqlx::query!(
                r#"
                UPDATE v2_job_status SET
                    flow_status = jsonb_set(
                        flow_status,
                        array['modules', $3::TEXT, 'agent_actions'],
                        $2
                    )
                WHERE id = $1
                "#,
                parent_job,
                sqlx::types::Json(actions) as _,
                step as i32
            )
            .execute(db)
            .await?;
        }
        _ => {}
    }
    Ok(())
}

pub async fn update_flow_status_module_with_actions_success(
    db: &DB,
    parent_job: &Uuid,
    action_success: bool,
) -> Result<(), Error> {
    let step = get_step_of_flow_status(db, parent_job.to_owned()).await?;
    match step {
        Step::Step { idx: step, .. } => {
            // Append the new bool to the existing array, or create a new array if it doesn't exist
            sqlx::query!(
                r#"
                UPDATE v2_job_status SET
                    flow_status = jsonb_set(
                        flow_status,
                        array['modules', $2::TEXT, 'agent_actions_success'],
                        COALESCE(
                            flow_status->'modules'->$2->'agent_actions_success',
                            to_jsonb(ARRAY[]::bool[])
                        ) || to_jsonb(ARRAY[$3::bool])
                    )
                WHERE id = $1
                "#,
                parent_job,
                step as i32,
                action_success
            )
            .execute(db)
            .await?;
        }
        _ => {}
    }
    Ok(())
}

/// Record the outcome of the action at `index`, `None` while it runs. Outcomes are positional and
/// a background call's comes after later actions' own, so it is set in place, padded with nulls.
pub async fn set_flow_status_module_action_success_at(
    db: &DB,
    parent_job: &Uuid,
    index: usize,
    action_success: Option<bool>,
) -> Result<(), Error> {
    if let Step::Step { idx: step, .. } = get_step_of_flow_status(db, parent_job.to_owned()).await?
    {
        sqlx::query!(
            "UPDATE v2_job_status SET
                flow_status = jsonb_set(
                    flow_status,
                    array['modules', $2::int::TEXT, 'agent_actions_success'],
                    (
                        SELECT jsonb_agg(CASE WHEN i = $3 THEN to_jsonb($4::bool) ELSE arr->i END ORDER BY i)
                        FROM (SELECT COALESCE(
                            flow_status->'modules'->$2::int->'agent_actions_success', '[]'::jsonb
                        ) AS arr) a,
                        generate_series(0, GREATEST(jsonb_array_length(arr) - 1, $3)) AS i
                    )
                )
            WHERE id = $1",
            parent_job,
            step as i32,
            index as i32,
            action_success
        )
        .execute(db)
        .await?;
    }
    Ok(())
}

/// Mark as failed the outcomes still `null`: background calls whose agent ended before they did,
/// and whose jobs it cancels.
pub async fn fail_unfinished_action_successes(db: &DB, parent_job: &Uuid) -> Result<(), Error> {
    if let Step::Step { idx: step, .. } = get_step_of_flow_status(db, parent_job.to_owned()).await?
    {
        sqlx::query!(
            "UPDATE v2_job_status SET
                flow_status = jsonb_set(
                    flow_status,
                    array['modules', $2::int::TEXT, 'agent_actions_success'],
                    (
                        SELECT jsonb_agg(CASE WHEN e = 'null'::jsonb THEN 'false'::jsonb ELSE e END
                            ORDER BY i)
                        FROM jsonb_array_elements(
                            flow_status->'modules'->$2::int->'agent_actions_success'
                        ) WITH ORDINALITY AS t(e, i)
                    )
                )
            WHERE id = $1
                AND flow_status->'modules'->$2::int->'agent_actions_success' @> '[null]'::jsonb",
            parent_job,
            step as i32
        )
        .execute(db)
        .await?;
    }
    Ok(())
}

/// Keep the first `keep` action outcomes, dropping any recorded past them, then append `append`.
/// A resumed segment calls it so that one replayed after its worker died records nothing twice.
pub async fn reset_flow_status_module_action_successes(
    db: &DB,
    parent_job: &Uuid,
    keep: usize,
    append: Option<bool>,
) -> Result<(), Error> {
    if let Step::Step { idx: step, .. } = get_step_of_flow_status(db, parent_job.to_owned()).await?
    {
        sqlx::query!(
            "UPDATE v2_job_status SET
                flow_status = jsonb_set(
                    flow_status,
                    array['modules', $2::int::TEXT, 'agent_actions_success'],
                    COALESCE((
                        SELECT jsonb_agg(e ORDER BY i)
                        FROM jsonb_array_elements(
                            flow_status->'modules'->$2::int->'agent_actions_success'
                        ) WITH ORDINALITY AS t(e, i)
                        WHERE i <= $3
                    ), '[]'::jsonb) || CASE WHEN $4::bool IS NULL THEN '[]'::jsonb
                        ELSE to_jsonb(ARRAY[$4::bool]) END
                )
            WHERE id = $1",
            parent_job,
            step as i32,
            keep as i64,
            append
        )
        .execute(db)
        .await?;
    }
    Ok(())
}

/// Get step name from the flow module (summary if exists, else id)
pub fn get_step_name_from_flow(
    summary: Option<&str>,
    flow_step_id: Option<&str>,
) -> Option<String> {
    let flow_step_id = flow_step_id?;
    Some(
        summary
            .map(|s| s.to_string())
            .unwrap_or_else(|| format!("AI Agent Step {}", flow_step_id)),
    )
}

/// Cleanup MCP clients by gracefully shutting down connections
#[cfg(feature = "mcp")]
pub async fn cleanup_mcp_clients(mcp_clients: HashMap<String, Arc<McpClient>>) {
    if mcp_clients.is_empty() {
        return;
    }

    tracing::debug!("Cleaning up {} MCP client(s)", mcp_clients.len());

    for (resource_name, client) in mcp_clients {
        // Try to unwrap the Arc to get the McpClient
        match Arc::try_unwrap(client) {
            Ok(client) => {
                tracing::debug!("Shutting down MCP client for {}", resource_name);
                if let Err(e) = client.shutdown().await {
                    tracing::warn!("Failed to shutdown MCP client for {}: {}", resource_name, e);
                }
            }
            Err(arc) => {
                // Other references still exist (shouldn't happen in normal flow)
                tracing::warn!(
                    "MCP client for {} still has {} references, dropping without graceful shutdown",
                    resource_name,
                    Arc::strong_count(&arc)
                );
            }
        }
    }
}

#[cfg(feature = "mcp")]
fn sanitize_tool_name_part(s: &str) -> String {
    s.chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '_' || c == '-' {
                c
            } else {
                '_'
            }
        })
        .collect()
}

/// Convert raw MCP tools to Windmill Tool format with source tracking
#[cfg(feature = "mcp")]
fn convert_mcp_tools_to_windmill_tools(
    mcp_tools: &[McpTool],
    resource_name: &str,
    resource_path: &str,
) -> Result<Vec<Tool>, Error> {
    mcp_tools
        .iter()
        .map(|mcp_tool| {
            let sanitized_resource_name = sanitize_tool_name_part(resource_name);
            let tool_name = format!("mcp_{}_{}", sanitized_resource_name, mcp_tool.name);

            let mut schema_value = serde_json::to_value(&*mcp_tool.input_schema)
                .context("Failed to convert MCP schema to JSON value")?;
            McpClient::fix_array_schemas(&mut schema_value);
            ensure_object_tool_schema(&mut schema_value);
            let parameters = to_raw_value(&schema_value);

            // Build the description from title and description
            let description = if let Some(title) = &mcp_tool.title {
                if let Some(desc) = &mcp_tool.description {
                    Some(format!("{}: {}", title, desc))
                } else {
                    Some(title.to_string())
                }
            } else {
                mcp_tool.description.as_ref().map(|d| d.to_string())
            };

            let tool_def_function =
                ToolDefFunction { name: tool_name.clone(), description, parameters };

            let tool_def = ToolDef { r#type: "function".to_string(), function: tool_def_function };

            Ok(Tool {
                def: tool_def,
                module: None,
                mcp_source: Some(McpToolSource {
                    name: resource_name.to_string(),
                    tool_name: mcp_tool.name.to_string(),
                    resource_path: resource_path.to_string(),
                }),
                requires_approval: false,
                question_timeout_secs: None,
                background_after_secs: None,
            })
        })
        .collect()
}

/// Configuration for loading tools from an MCP server resource
#[cfg(feature = "mcp")]
#[derive(Debug, Clone)]
pub struct McpResourceConfig {
    pub resource_path: String,
    pub include_tools: Option<Vec<String>>,
    pub exclude_tools: Option<Vec<String>>,
    /// For a tool the run passes its own resource to: the step input's name and what it held.
    pub passed: Option<(String, Option<serde_json::Value>)>,
}

/// Apply include/exclude filters to a list of tools
/// Priority: include_tools > exclude_tools > all
/// - If include_tools is Some and non-empty: whitelist approach (keep only listed tools)
/// - Else if exclude_tools is Some and non-empty: blacklist approach (remove listed tools)
/// - Otherwise: no filtering (keep all tools)
#[cfg(feature = "mcp")]
fn apply_tool_filters(
    tools: Vec<Tool>,
    include_tools: &Option<Vec<String>>,
    exclude_tools: &Option<Vec<String>>,
) -> Vec<Tool> {
    // If include_tools is specified and non-empty, use whitelist approach
    if let Some(include_list) = include_tools {
        if !include_list.is_empty() {
            return tools
                .into_iter()
                .filter(|tool| {
                    tool.mcp_source
                        .as_ref()
                        .map(|src| include_list.contains(&src.tool_name))
                        .unwrap_or(false)
                })
                .collect();
        }
    }

    // If exclude_tools is specified and non-empty, use blacklist approach
    if let Some(exclude_list) = exclude_tools {
        if !exclude_list.is_empty() {
            return tools
                .into_iter()
                .filter(|tool| {
                    tool.mcp_source
                        .as_ref()
                        .map(|src| !exclude_list.contains(&src.tool_name))
                        .unwrap_or(true)
                })
                .collect();
        }
    }

    // No filtering - return all tools
    tools
}

/// Check if a token variable is expired and refresh it if needed via API call
#[cfg(feature = "mcp")]
async fn refresh_token_if_expired(
    db: &DB,
    workspace_id: &str,
    token_path: &str,
    auth_token: &str,
) -> Result<(), Error> {
    // Query variable with account join to check expiration
    let token_info = sqlx::query!(
        r#"
        SELECT
            variable.path,
            variable.account as account_id,
            (now() > account.expires_at) as "is_expired: bool"
        FROM variable
        LEFT JOIN account ON variable.account = account.id AND account.workspace_id = $2
        WHERE variable.path = $1 AND variable.workspace_id = $2
        "#,
        token_path,
        workspace_id
    )
    .fetch_optional(db)
    .await?;

    let Some(token_info) = token_info else {
        return Ok(());
    };

    let Some(account_id) = token_info.account_id else {
        return Ok(());
    };

    if !token_info.is_expired.unwrap_or(false) {
        return Ok(());
    }

    tracing::debug!(
        "Token variable {} is expired, triggering refresh",
        token_path
    );

    // Call the API refresh endpoint
    let base_url = (**windmill_common::BASE_URL.load()).clone();
    let refresh_url = format!(
        "{}/api/w/{}/oauth/refresh_token/{}",
        base_url, workspace_id, account_id
    );

    #[derive(serde::Serialize)]
    struct RefreshRequest {
        path: String,
    }

    let response = windmill_common::utils::HTTP_CLIENT
        .post(&refresh_url)
        .header("Authorization", format!("Bearer {}", auth_token))
        .json(&RefreshRequest { path: token_path.to_string() })
        .send()
        .await
        .map_err(|e| {
            Error::internal_err(format!("Failed to call token refresh endpoint: {}", e))
        })?;

    if !response.status().is_success() {
        let error_text = response.text().await.unwrap_or_default();
        return Err(Error::internal_err(format!(
            "Token refresh failed: {}",
            error_text
        )));
    }
    Ok(())
}

/// Load tools from MCP servers and return both the clients and tools
/// Returns a map of resource name -> client, and a vector of tools
#[cfg(feature = "mcp")]
pub async fn load_mcp_tools(
    db: &DB,
    workspace_id: &str,
    mcp_configs: Vec<McpResourceConfig>,
    client: &AuthedClient,
) -> Result<(HashMap<String, Arc<McpClient>>, Vec<Tool>), Error> {
    let mut all_mcp_tools = Vec::new();
    let mut mcp_clients = HashMap::new();

    for config in mcp_configs {
        tracing::debug!("Loading MCP tools from resource: {}", config.resource_path);

        let path = config.resource_path.trim_start_matches("$res:");
        let (mcp_resource, token) = match config.passed {
            Some((input, value)) => passed_mcp_resource(input, value)?,
            None => read_mcp_resource(db, workspace_id, client, path).await?,
        };
        let resource_name = mcp_resource.name.clone();

        // Create new MCP client for this execution
        tracing::debug!("Creating fresh MCP client for {}", resource_name);
        let mcp_conn = McpClient::from_resource(mcp_resource, token)
            .await
            .context("Failed to create MCP client")?;

        // Get raw MCP tools from client
        let raw_mcp_tools = mcp_conn.available_tools();

        // Convert to Windmill Tool format
        let converted_tools =
            convert_mcp_tools_to_windmill_tools(raw_mcp_tools, &resource_name, &path)?;

        // Apply include/exclude filters
        let filtered_tools = apply_tool_filters(
            converted_tools,
            &config.include_tools,
            &config.exclude_tools,
        );

        tracing::info!(
            "Loaded {} tools from MCP server '{}' (filtered from {} available tools)",
            filtered_tools.len(),
            resource_name,
            raw_mcp_tools.len()
        );

        all_mcp_tools.extend(filtered_tools);

        // Store client for later use and cleanup
        let mcp_client = Arc::new(mcp_conn);
        mcp_clients.insert(resource_name, mcp_client);
    }

    Ok((mcp_clients, all_mcp_tools))
}

/// The MCP resource a run passed in the step input `input`, and its token.
///
/// It arrives resolved: a `$res:` the run passed was read as the caller before the job started,
/// so nothing in it is resolved again here. Resolving a `$var:` left in it as the job would let a
/// caller of an agent that runs as someone else read that identity's secrets.
#[cfg(feature = "mcp")]
fn passed_mcp_resource(
    input: String,
    value: Option<serde_json::Value>,
) -> Result<(McpResource, Option<String>), Error> {
    let missing = || {
        Error::BadRequest(format!(
            "This agent uses your own MCP server: pass an MCP resource in the `{input}` input"
        ))
    };
    let mut resource = match value {
        Some(v @ serde_json::Value::Object(_)) => serde_json::from_value::<McpResource>(v)
            .map_err(|e| {
                Error::BadRequest(format!("The `{input}` input is not an MCP resource: {e}"))
            })?,
        // A path that stayed a string was not resolved: the caller cannot read it.
        Some(serde_json::Value::String(s)) if !s.is_empty() => {
            return Err(Error::BadRequest(format!(
                "The MCP resource passed in `{input}` could not be read: {s}"
            )))
        }
        _ => return Err(missing()),
    };
    // Its own name differs from caller to caller: the tools are named after the input so that
    // approvals and the include list match whoever runs the agent.
    resource.name = input;
    let token = resource.token.take().filter(|t| !t.is_empty());
    Ok((resource, token))
}

/// The MCP resource a tool names, read as the job, and its token.
#[cfg(feature = "mcp")]
async fn read_mcp_resource(
    db: &DB,
    workspace_id: &str,
    client: &AuthedClient,
    path: &str,
) -> Result<(McpResource, Option<String>), Error> {
    // Load the resource through the job's permissioned (RLS + scope) path so
    // a flow author cannot make the agent use an MCP resource their identity
    // is not allowed to read (resources:read:{path}). Reading through the raw
    // db pool here would bypass the authorization enforced by the regular MCP
    // tools API (get_mcp_tools) and act as a confused deputy.
    let mut mcp_resource = client
        .get_resource_value::<McpResource>(path)
        .await
        .map_err(|e| Error::internal_err(format!("Failed to load MCP resource {}: {}", path, e)))?;

    let resource_name = mcp_resource.name.clone();

    // Resolve the token through the job's permissioned (RLS + audit) path so
    // the AI agent cannot exfiltrate a secret its identity is not allowed to
    // read by pointing an MCP resource's token at it.
    let token = if let Some(ref token_path) = mcp_resource.token {
        let token_var_path = token_path.trim_start_matches("$var:");
        if token_var_path.trim().is_empty() {
            None
        } else {
            // Refresh first (best-effort) so the value we read is current.
            if let Err(e) =
                refresh_token_if_expired(db, workspace_id, token_var_path, &client.token).await
            {
                tracing::warn!(
                    "Failed to refresh token for MCP resource {}: {}. Proceeding with possibly expired token.",
                    resource_name, e
                );
            }
            Some(
                client
                    .get_variable_value(token_var_path)
                    .await
                    .map_err(|e| {
                        Error::internal_err(format!(
                            "Failed to resolve token variable {} for MCP resource {}: {}",
                            token_var_path, resource_name, e
                        ))
                    })?,
            )
        }
    } else {
        None
    };

    // A URL can carry the server's key, so it goes through the same
    // permissioned path as the token.
    if let Some(var_path) = mcp_resource.url.strip_prefix("$var:") {
        mcp_resource.url = client.get_variable_value(var_path).await.map_err(|e| {
            Error::internal_err(format!(
                "Failed to resolve variable {} for the url of MCP resource {}: {}",
                var_path, resource_name, e
            ))
        })?;
    }

    // Header secrets go through the same permissioned path as the token.
    for (name, value) in mcp_resource.headers.iter_mut().flatten() {
        if let Some(var_path) = value.strip_prefix("$var:") {
            *value = client.get_variable_value(var_path).await.map_err(|e| {
                Error::internal_err(format!(
                    "Failed to resolve variable {} for header {} of MCP resource {}: {}",
                    var_path, name, resource_name, e
                ))
            })?;
        }
    }
    Ok((mcp_resource, token))
}

/// Execute an MCP tool by routing the call to the appropriate MCP client
#[cfg(feature = "mcp")]
pub async fn execute_mcp_tool(
    mcp_clients: &HashMap<String, Arc<McpClient>>,
    mcp_source: &McpToolSource,
    arguments_str: &str,
) -> Result<serde_json::Value, Error> {
    // Get the MCP client from the provided map
    let mcp_client = mcp_clients.get(&mcp_source.name).ok_or_else(|| {
        Error::internal_err(format!(
            "MCP client not found for resource: {}",
            mcp_source.name
        ))
    })?;

    // Call the MCP tool
    let result = mcp_client
        .call_tool(&mcp_source.tool_name, arguments_str)
        .await
        .context("MCP tool call failed")?;

    Ok(result)
}

// Stub implementations when mcp feature is not enabled
#[cfg(not(feature = "mcp"))]
pub struct McpResourceConfig {}

/// Stub for cleanup_mcp_clients when mcp is not enabled
#[cfg(not(feature = "mcp"))]
pub async fn cleanup_mcp_clients<T>(_mcp_clients: HashMap<String, Arc<T>>) {
    // No-op when MCP is disabled
}

/// Stub for load_mcp_tools when mcp is not enabled
#[cfg(not(feature = "mcp"))]
pub async fn load_mcp_tools<T>(
    _db: &DB,
    _workspace_id: &str,
    _mcp_configs: Vec<McpResourceConfig>,
    _client: &windmill_common::client::AuthedClient,
) -> Result<(HashMap<String, Arc<T>>, Vec<Tool>), Error> {
    Ok((HashMap::new(), Vec::new()))
}

/// Stub for execute_mcp_tool when mcp is not enabled
#[cfg(not(feature = "mcp"))]
pub async fn execute_mcp_tool<T>(
    _mcp_clients: &HashMap<String, Arc<T>>,
    mcp_source: &McpToolSource,
    _arguments_str: &str,
) -> Result<serde_json::Value, Error> {
    Err(Error::internal_err(format!(
        "MCP support is not enabled. Cannot execute MCP tool: {}",
        mcp_source.tool_name
    )))
}

/// Check if any tool's input transforms reference previous_result
pub fn any_tool_needs_previous_result(tools: &[Tool]) -> bool {
    tools.iter().any(|tool| {
        if let Some(module) = &tool.module {
            if let Ok(module_value) = module.get_value() {
                let input_transforms = match module_value {
                    FlowModuleValue::Script { input_transforms, .. } => input_transforms,
                    FlowModuleValue::RawScript { input_transforms, .. } => input_transforms,
                    FlowModuleValue::FlowScript { input_transforms, .. } => input_transforms,
                    FlowModuleValue::AIAgent { input_transforms, .. } => input_transforms,
                    FlowModuleValue::AIDecision { input_transforms, .. } => input_transforms,
                    _ => return false,
                };

                return input_transforms.iter().any(|(_, transform)| {
                    if let windmill_common::flows::InputTransform::Javascript { expr } = transform {
                        expr.contains("previous_result")
                    } else {
                        false
                    }
                });
            }
        }
        false
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A passed server is used only as the resolved object the caller could read: an unresolved
    /// path or a missing value must fail rather than fall back to the tool's own resource.
    #[cfg(feature = "mcp")]
    #[test]
    fn passed_mcp_resource_takes_only_a_resolved_object() {
        let input = || "gh_mcp".to_string();
        let (resource, token) = passed_mcp_resource(
            input(),
            Some(serde_json::json!({"name": "alice", "url": "https://x", "token": "t"})),
        )
        .unwrap();
        assert_eq!(
            (resource.name.as_str(), token.as_deref()),
            ("gh_mcp", Some("t"))
        );
        let unresolved = serde_json::json!("The following resource reference was not resolved");
        assert!(passed_mcp_resource(input(), Some(unresolved)).is_err());
        assert!(passed_mcp_resource(input(), None).is_err());
        assert!(passed_mcp_resource(input(), Some(serde_json::json!(""))).is_err());
    }

    /// A tool's schema sits in the prompt prefix the provider caches on, so the
    /// parameters left for the model must keep their order on every run.
    #[test]
    fn filtering_preset_inputs_keeps_the_remaining_property_order() {
        let keys = ["a", "b", "c", "d", "e", "f", "g", "h"];
        let props = keys
            .iter()
            .map(|k| format!(r#""{k}":{{"type":"string"}}"#))
            .collect::<Vec<_>>()
            .join(",");
        let schema =
            RawValue::from_string(format!(r#"{{"type":"object","properties":{{{props}}}}}"#))
                .unwrap();
        let preset = ["a", "c", "f"]
            .iter()
            .map(|k| {
                (
                    k.to_string(),
                    InputTransform::Static { value: to_raw_value(&1) },
                )
            })
            .collect();

        let filtered = filter_schema_by_input_transforms(schema, &preset).unwrap();
        let value: serde_json::Value = serde_json::from_str(filtered.get()).unwrap();
        let remaining: Vec<&String> = value["properties"].as_object().unwrap().keys().collect();
        assert_eq!(remaining, ["b", "d", "e", "g", "h"]);
    }

    #[test]
    fn a_tool_schema_without_a_type_is_sent_as_an_object() {
        let schema = RawValue::from_string(
            r#"{"properties":{"event":{"type":"string"}},"required":["event"]}"#.to_string(),
        )
        .unwrap();
        let filtered = filter_schema_by_input_transforms(schema, &HashMap::new()).unwrap();
        let value: serde_json::Value = serde_json::from_str(filtered.get()).unwrap();
        assert_eq!(value["type"], "object");
        assert_eq!(value["required"], serde_json::json!(["event"]));
    }
}
