//! The AI session's toolset (`crate::ai_session_tools`) as MCP serves it.

use serde_json::{json, Map, Value};
use windmill_mcp::server::{
    BackendResult, CallToolResult, ContentBlock, ErrorData, MetaObject, SessionAccess, Tool,
    ToolAnnotations,
};

use crate::ai_session_tools::{self as tools, CallRefused};

pub(super) use tools::{generic_session_instructions, prompt_profile, session_instructions, Ctx};

pub(super) fn access(access: SessionAccess) -> tools::SessionAccess {
    match access {
        SessionAccess::ReadOnly => tools::SessionAccess::ReadOnly,
        SessionAccess::ReadAndRun => tools::SessionAccess::ReadAndRun,
        SessionAccess::Full => tools::SessionAccess::Full,
    }
}

/// Claude clients keep an MCP result in context only up to a token budget well under the
/// authoring references `get_instructions` returns, unless the tool raises it. Above the
/// runner's own cap on a result, so that cap is the one that applies.
fn result_size_meta() -> MetaObject {
    let mut meta = Map::new();
    meta.insert("anthropic/maxResultSizeChars".to_string(), 100_000.into());
    MetaObject(meta)
}

/// The destructive tools a card may call, each from a button the user presses. Every
/// other destructive tool is hidden from cards: a card acts as the user with no one
/// confirming.
const CARD_ACTIONS: &[&str] = &["deploy_workspace_item", "cancel_job"];

/// A tool's display name, which Claude shows in its tool list and approval prompts.
fn tool_title(name: &str) -> String {
    let words: Vec<String> = name
        .split('_')
        .map(|word| match word {
            "db" | "sql" | "json" | "s3" => word.to_uppercase(),
            _ => word.to_string(),
        })
        .collect();
    let title = words.join(" ");
    let mut chars = title.chars();
    chars
        .next()
        .map(|first| first.to_uppercase().chain(chars).collect())
        .unwrap_or_default()
}

/// The MCP Apps view a client that renders them draws these tools' results in. It draws
/// what the tool put in its result's `_meta` (`Ctx::view`), or loads it with `load_card`
/// from the call named in `structuredContent`, and acts by calling tools. Hosts cache a
/// view by its URI: bump the version when a change breaks what the deployed card reads.
pub(super) const CARD_URI: &str = "ui://windmill/card-v5";
const CARD_HTML: &str = include_str!("card.html");

/// The `ui://` views the session's tools render in, as `(uri, html)`.
pub(super) fn session_views() -> &'static [(&'static str, &'static str)] {
    &[(CARD_URI, CARD_HTML)]
}

/// `granted` is the token's own access, before a workspace lowers it: the fork tools are listed
/// for a full token, and each call checks the workspace's.
pub(super) fn session_tools(session_access: SessionAccess, granted: SessionAccess) -> Vec<Tool> {
    let access = access(session_access);
    let forks = (granted == SessionAccess::Full)
        .then(tools::fork_definitions)
        .into_iter()
        .flatten()
        .map(|(name, description, schema)| {
            let Value::Object(schema) = schema else {
                unreachable!("a fork tool's schema is an object")
            };
            let mut meta = result_size_meta();
            meta.0
                .insert("ui".into(), json!({ "visibility": ["model"] }));
            let title = tool_title(name);
            Tool::new(name, description, schema)
                .with_title(title.clone())
                .with_annotations(
                    ToolAnnotations::with_title(title)
                        .read_only(false)
                        .destructive(name == "delete_fork")
                        // Git sync creates the fork's branch in the workspace's repository.
                        .open_world(name == "create_fork"),
                )
                .with_meta(meta)
        });
    tools::session_tools(access)
        .map(|tool| {
            let mut meta = result_size_meta();
            if tool.destructive && !CARD_ACTIONS.contains(&tool.name) {
                meta.0
                    .insert("ui".into(), json!({ "visibility": ["model"] }));
            }
            let title = tool_title(tool.name);
            Tool::new(tool.name, tool.description, tool.parameters.clone())
                .with_title(title.clone())
                .with_annotations(
                    ToolAnnotations::with_title(title)
                        .read_only(tool.read_only)
                        .destructive(tool.destructive)
                        .open_world(tool.open_world),
                )
                .with_meta(meta)
        })
        .chain(
            tools::view_definitions()
                .into_iter()
                .filter(|(name, ..)| tools::view_allowed(name, access))
                .map(|(name, description, schema)| {
                    let mut meta = result_size_meta();
                    // A file's base64, which no model reads: up to 40M characters, and 53.3M
                    // for an inline SVG, whose 40M characters of markup it encodes.
                    if name == tools::LOAD_FILE {
                        meta.0
                            .insert("anthropic/maxResultSizeChars".into(), 60_000_000.into());
                    }
                    let ui = if tools::APP_ONLY.contains(&name) {
                        json!({ "resourceUri": CARD_URI, "visibility": ["app"] })
                    } else {
                        json!({ "resourceUri": CARD_URI })
                    };
                    meta.0.insert("ui".into(), ui);
                    let Value::Object(schema) = schema else {
                        unreachable!("a view tool's schema is an object")
                    };
                    let title = tool_title(name);
                    Tool::new(name, description, schema)
                        .with_title(title.clone())
                        .with_annotations(
                            ToolAnnotations::with_title(title)
                                .read_only(true)
                                .destructive(false)
                                .open_world(false),
                        )
                        .with_meta(meta)
                }),
        )
        .chain(forks)
        .collect()
}

/// Tools allowed when a session token carries `mcp:folders:` scopes.
/// Workspace-wide or ID-addressed tools (e.g. `list_runs`, `get_run`, `list_datatables`,
/// `create_fork`) are intentionally excluded while folder scoping is active.
const FOLDER_SCOPED_ITEM_TOOLS: &[&str] = &[
    "get_script",
    "get_flow",
    "get_app",
    "get_resource",
    "get_variable",
    "get_schedule",
    "get_trigger",
    "get_item",
    "read_workspace_item",
    "get_db_schema",
    "diff",
    "show_item",
    "show_deploy_review",
    "write_script",
    "write_flow",
    "write_app",
    "write_resource",
    "write_variable",
    "write_schedule",
    "write_trigger",
    "deploy_workspace_item",
    "delete_workspace_item",
    "run_script",
    "run_flow",
    "run_agent",
];

const FOLDER_SCOPED_LIST_TOOLS: &[&str] = &[
    "list_workspace_items",
    "search_workspace_items",
    "list_scripts",
    "list_flows",
    "list_apps",
    "list_resources",
    "list_variables",
    "list_schedules",
    "list_triggers",
];

const FOLDER_SCOPED_META_TOOLS: &[&str] = &["get_instructions", "list_workspaces"];

fn is_path_key(key: &str) -> bool {
    let lower = key.to_ascii_lowercase();
    lower.contains("path") || lower == "folder" || lower == "prefix"
}

fn looks_like_windmill_path(s: &str) -> bool {
    let cleaned = s.trim().trim_start_matches('/');
    cleaned.starts_with("f/") || cleaned.starts_with("u/") || cleaned.starts_with("g/")
}

fn validate_paths_recursive(
    scope_config: &windmill_mcp::McpScopeConfig,
    folders: &[String],
    value: &Value,
    parent_key: Option<&str>,
) -> BackendResult<bool> {
    let mut saw_path = false;
    match value {
        Value::String(s) => {
            let trimmed = s.trim();
            if trimmed.is_empty() {
                return Ok(false);
            }
            let key_is_path = parent_key.is_some_and(is_path_key);
            let candidate = if parent_key.is_some_and(|k| k.eq_ignore_ascii_case("folder"))
                && !looks_like_windmill_path(trimmed)
            {
                format!("f/{trimmed}")
            } else {
                trimmed.trim_start_matches('/').to_string()
            };
            if looks_like_windmill_path(&candidate) || key_is_path {
                if looks_like_windmill_path(&candidate) {
                    saw_path = true;
                    if !scope_config.allows_folder_path(&candidate) {
                        return Err(ErrorData::invalid_request(
                            format!(
                                "Path `{trimmed}` is outside this token's allowed folders ({})",
                                folders.join(", ")
                            ),
                            None,
                        ));
                    }
                } else if key_is_path && !scope_config.allows_folder_path(&candidate) {
                    return Err(ErrorData::invalid_request(
                        format!(
                            "Path `{trimmed}` is outside this token's allowed folders ({})",
                            folders.join(", ")
                        ),
                        None,
                    ));
                }
            }
        }
        Value::Object(map) => {
            for (k, v) in map {
                if validate_paths_recursive(scope_config, folders, v, Some(k))? {
                    saw_path = true;
                }
            }
        }
        Value::Array(arr) => {
            for v in arr {
                if validate_paths_recursive(scope_config, folders, v, parent_key)? {
                    saw_path = true;
                }
            }
        }
        _ => {}
    }
    Ok(saw_path)
}

fn enforce_session_folder_scopes(
    scopes: Option<&[String]>,
    name: &str,
    args: &mut Value,
) -> BackendResult<()> {
    let Some(scopes) = scopes else {
        return Ok(());
    };
    let scope_config = windmill_mcp::parse_mcp_scopes(scopes)
        .map_err(|e| ErrorData::invalid_params(e, None))?;
    let Some(ref folders) = scope_config.folders else {
        return Ok(());
    };
    if folders.is_empty() {
        return Ok(());
    }

    if FOLDER_SCOPED_META_TOOLS.contains(&name) {
        return Ok(());
    }

    if FOLDER_SCOPED_LIST_TOOLS.contains(&name) {
        let saw_path = validate_paths_recursive(&scope_config, folders, args, None)?;
        if !saw_path {
            if folders.len() == 1 {
                let prefix = format!(
                    "{}/",
                    folders[0]
                        .trim()
                        .trim_start_matches('/')
                        .trim_end_matches("/*")
                        .trim_end_matches('/')
                );
                if let Some(obj) = args.as_object_mut() {
                    obj.insert("path_prefix".to_string(), Value::String(prefix));
                }
            } else {
                return Err(ErrorData::invalid_request(
                    format!(
                        "Tool `{name}` requires a `path_prefix` inside this token's allowed folders ({})",
                        folders.join(", ")
                    ),
                    None,
                ));
            }
        }
        return Ok(());
    }

    if FOLDER_SCOPED_ITEM_TOOLS.contains(&name) {
        let saw_path = validate_paths_recursive(&scope_config, folders, args, None)?;
        if !saw_path {
            return Err(ErrorData::invalid_request(
                format!(
                    "Tool `{name}` requires a path inside this token's allowed folders ({})",
                    folders.join(", ")
                ),
                None,
            ));
        }
        return Ok(());
    }

    Err(ErrorData::invalid_request(
        format!(
            "Tool `{name}` is not available with folder-scoped tokens ({})",
            folders.join(", ")
        ),
        None,
    ))
}

pub(super) async fn call_session_tool(
    ctx: &Ctx<'_>,
    name: &str,
    mut args: Value,
) -> BackendResult<CallToolResult> {
    enforce_session_folder_scopes(ctx.auth.scopes.as_deref(), name, &mut args)?;
    let call = json!({ "tool": name, "workspace_id": ctx.w_id, "arguments": args.clone() });
    let outcome =
        tools::call_session_tool(ctx, name, args)
            .await
            .map_err(|refused| match refused {
                CallRefused::NotAllowed(message) => ErrorData::invalid_request(message, None),
                CallRefused::UnknownTool(message) | CallRefused::NotAvailable(message) => {
                    ErrorData::invalid_params(message, None)
                }
            })?;
    windmill_common::feature_usage::log_feature_usage("mcp_workspace", "tool_call", name);
    let mut content = vec![ContentBlock::text(outcome.text)];
    if !outcome.is_error {
        let images = std::mem::take(&mut *ctx.images.lock().unwrap());
        content.extend(
            images
                .into_iter()
                .map(|image| ContentBlock::image(image.data, image.mime_type)),
        );
    }
    let mut result = if outcome.is_error {
        CallToolResult::error(content)
    } else {
        CallToolResult::success(content)
    };
    if let Some((key, view)) = ctx.view.lock().unwrap().take() {
        result.structured_content = Some(structured_content(name, call, key, &view));
        // A file's bytes, up to 53.3M characters, ride once.
        if name != tools::LOAD_FILE {
            result.meta = Some(MetaObject(Map::from_iter([(key.to_string(), view)])));
        }
    }
    Ok(result)
}

/// Codex's and ChatGPT's models read `structuredContent`, so a show tool's names only its
/// call. An app-only tool's holds its data: only the card calls it.
fn structured_content(name: &str, call: Value, key: &str, view: &Value) -> Value {
    if tools::APP_ONLY.contains(&name) {
        json!({ key: view })
    } else {
        call
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn no_card_can_call_a_destructive_tool_but_deploy_and_cancel() {
        for tool in session_tools(SessionAccess::Full, SessionAccess::Full) {
            let name = tool.name.as_ref();
            let destructive = tool.annotations.as_ref().and_then(|a| a.destructive_hint);
            if destructive == Some(true) {
                let ui = tool.meta.as_ref().and_then(|m| m.0.get("ui"));
                let model_only = ui == Some(&json!({ "visibility": ["model"] }));
                assert_eq!(
                    model_only,
                    !matches!(name, "deploy_workspace_item" | "cancel_job"),
                    "{name}"
                );
            }
        }
    }

    /// The card loads its data through `load_card` and files through `load_file`; a model
    /// that could call them would read every card's data and whole files, which the show
    /// tools keep out of its context.
    #[test]
    fn only_the_card_loaders_are_hidden_from_the_model() {
        let app_only: Vec<String> = session_tools(SessionAccess::Full, SessionAccess::Full)
            .into_iter()
            .filter(|tool| {
                let ui = tool.meta.as_ref().and_then(|m| m.0.get("ui"));
                ui.and_then(|ui| ui.get("visibility")) == Some(&json!(["app"]))
            })
            .map(|tool| tool.name.to_string())
            .collect();
        assert_eq!(app_only, ["load_file", "load_card"]);
    }

    #[test]
    fn only_the_card_loaders_put_their_data_in_structured_content() {
        let call = json!({ "tool": "show_run", "workspace_id": "w", "arguments": { "id": "1" } });
        let view = json!({ "status": "success", "logs": "tick" });
        assert_eq!(
            structured_content("show_run", call.clone(), "windmill/run", &view),
            call
        );
        assert_eq!(
            structured_content("load_card", call, "windmill/run", &view),
            json!({ "windmill/run": view })
        );
    }

    /// The ChatGPT directory wants every hint explicit, and Claude's a title on every tool.
    #[test]
    fn every_session_tool_has_a_title_and_explicit_hints() {
        for tool in session_tools(SessionAccess::Full, SessionAccess::Full) {
            let a = tool.annotations.as_ref().expect("annotations");
            assert!(tool.title.is_some() && a.title.is_some(), "{}", tool.name);
            assert!(
                a.read_only_hint.is_some()
                    && a.destructive_hint.is_some()
                    && a.open_world_hint.is_some(),
                "{}",
                tool.name
            );
        }
    }

    #[test]
    fn session_folder_scopes_block_nested_and_unscoped_bypasses() {
        let single_folder = vec![
            "mcp:all".to_string(),
            "mcp:session".to_string(),
            "mcp:folders:f/allowed".to_string(),
        ];
        let multi_folder = vec![
            "mcp:all".to_string(),
            "mcp:session".to_string(),
            "mcp:folders:f/a,f/b".to_string(),
        ];

        // In-folder path works
        let mut ok_args = json!({ "path": "f/allowed/my_script" });
        assert!(enforce_session_folder_scopes(Some(&single_folder), "get_script", &mut ok_args).is_ok());

        // Out-of-folder via get_db_schema's `resourcePath` is refused
        let mut db_args = json!({ "resourcePath": "u/alice/secret_db" });
        assert!(enforce_session_folder_scopes(Some(&single_folder), "get_db_schema", &mut db_args).is_err());

        // Leading slash out-of-folder is refused
        let mut slash_args = json!({ "path": "/f/forbidden/x" });
        assert!(enforce_session_folder_scopes(Some(&single_folder), "get_script", &mut slash_args).is_err());

        // Nested write_trigger.config.script_path outside folder is refused
        let mut trigger_args = json!({
            "kind": "http",
            "config": { "path": "f/allowed/trig", "script_path": "f/forbidden/run_me" }
        });
        assert!(enforce_session_folder_scopes(Some(&single_folder), "write_trigger", &mut trigger_args).is_err());

        // Nested write_schedule.advanced.script_path outside folder is refused
        let mut sched_args = json!({
            "path": "f/allowed/sched",
            "advanced": { "script_path": "f/forbidden/run_me" }
        });
        assert!(enforce_session_folder_scopes(Some(&single_folder), "write_schedule", &mut sched_args).is_err());

        // Workspace-wide / ID-based tools are refused when folder-scoped
        let mut runs_args = json!({});
        assert!(enforce_session_folder_scopes(Some(&single_folder), "list_runs", &mut runs_args).is_err());
        let mut run_args = json!({ "id": "0192-abc" });
        assert!(enforce_session_folder_scopes(Some(&single_folder), "get_run", &mut run_args).is_err());

        // Single-folder list_workspace_items({}) auto-injects path_prefix
        let mut list_args = json!({});
        assert!(enforce_session_folder_scopes(Some(&single_folder), "list_workspace_items", &mut list_args).is_ok());
        assert_eq!(list_args["path_prefix"], "f/allowed/");

        // Multi-folder list_workspace_items({}) requires explicit path_prefix inside allowed folders
        let mut multi_list = json!({});
        assert!(enforce_session_folder_scopes(Some(&multi_folder), "list_workspace_items", &mut multi_list).is_err());
        let mut multi_list_ok = json!({ "path_prefix": "f/b/" });
        assert!(enforce_session_folder_scopes(Some(&multi_folder), "list_workspace_items", &mut multi_list_ok).is_ok());
    }
}
