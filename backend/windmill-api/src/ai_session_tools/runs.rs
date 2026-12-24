//! Running scripts and flows, test runs on drafts, and reading runs back.

use std::collections::HashMap;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};
use windmill_common::flows::normalize_agent_ref;

use super::chat::{Effect, RunPhase};
use super::images::{
    decode_inline_image, not_image, read_slot, too_large, unreadable, Attachment, Fit, ReadSlot,
    Unattached, MAX_IMAGE_BYTES, MAX_SOURCE_BYTES, MAX_SOURCE_CHARS, MODEL_FIT,
};
use super::storage::{has_image_extension, read_s3_image};
use super::workspace::{
    api_message, get_draft, infer_script_schema, load_flow, load_script_to_run, path_enc,
};
use super::{enc, js_head, js_len, js_tail, opt_str_arg, pretty, str_arg, truthy, Ctx, ToolResult};

pub(super) const TOOLS: &[&str] = &[
    "test_run_script",
    "test_run_code",
    "run_script",
    "test_run_flow",
    "run_flow",
    "test_run_step",
    "test_run_agent",
    "run_agent",
    "list_runs",
    "get_run",
    "cancel_job",
    "list_pending_approvals",
    "approve_run",
];

pub(super) async fn call(ctx: &Ctx<'_>, name: &str, args: &Value) -> ToolResult {
    match name {
        "test_run_script" => test_run_script(ctx, args).await,
        "test_run_code" => test_run_code(ctx, args).await,
        "run_script" => run_deployed(ctx, args, false).await,
        "test_run_flow" => test_run_flow(ctx, args).await,
        "run_flow" => run_deployed(ctx, args, true).await,
        "test_run_step" => test_run_step(ctx, args).await,
        "test_run_agent" => test_run_agent(ctx, args).await,
        "run_agent" => run_agent(ctx, args).await,
        "list_runs" => list_runs(ctx, args).await,
        "get_run" => get_run(ctx, args).await,
        "cancel_job" => cancel_job(ctx, args).await,
        "list_pending_approvals" => list_pending_approvals(ctx, args).await,
        "approve_run" => approve_run(ctx, args).await,
        _ => unreachable!("{name} is not a runs tool"),
    }
}

const MAX_RESULT_LENGTH: usize = 12000;
const MAX_LOG_LENGTH: usize = 4000;
const DEFAULT_WAIT_MS: f64 = 15000.0;
const MAX_WAIT_MS: f64 = 120000.0;
const MAX_SUBMITTED_ARGS_LENGTH: usize = 4000;

/// `JSON.stringify(value, null, 1)`, the indent `get_run` renders with.
fn pretty1(value: &Value) -> String {
    let mut out = Vec::new();
    let formatter = serde_json::ser::PrettyFormatter::with_indent(b" ");
    let mut serializer = serde_json::Serializer::with_formatter(&mut out, formatter);
    value
        .serialize(&mut serializer)
        .expect("a JSON value serializes");
    String::from_utf8(out).unwrap_or_default()
}

// ============================================================================
// Job helpers shared with the other groups.
// ============================================================================

fn job_id(response: Value) -> String {
    match response {
        Value::String(id) => id.trim().to_string(),
        other => other.to_string(),
    }
}

/// Queue a script preview and return its job id. `path` files the run under an item.
pub(super) async fn run_script_preview(
    ctx: &Ctx<'_>,
    path: Option<&str>,
    language: &str,
    content: &str,
    args: Value,
) -> Result<String, String> {
    let mut body = Map::new();
    if let Some(path) = path {
        body.insert("path".into(), path.into());
    }
    body.insert("content".into(), content.into());
    body.insert("language".into(), language.into());
    body.insert("args".into(), args);
    ctx.post(&ctx.ws("jobs/run/preview"), Value::Object(body))
        .await
        .map(job_id)
}

/// Queue a flow preview of `value` and return its job id. `memory_id` names the
/// conversation a chat-enabled flow's run belongs to.
pub(super) async fn run_flow_preview(
    ctx: &Ctx<'_>,
    path: Option<&str>,
    value: &Value,
    args: Value,
    memory_id: Option<&str>,
) -> Result<String, String> {
    let mut body = Map::new();
    if let Some(path) = path {
        body.insert("path".into(), path.into());
    }
    body.insert("value".into(), value.clone());
    body.insert("args".into(), args);
    let query = memory_id
        .map(|id| format!("?memory_id={}", enc(id)))
        .unwrap_or_default();
    ctx.post(
        &ctx.ws(&format!("jobs/run/preview_flow{query}")),
        Value::Object(body),
    )
    .await
    .map(job_id)
}

/// How many seconds a run tool waits before leaving the job in the background, from
/// its `background` and `wait_seconds` arguments: 15 by default, 120 at most.
pub(super) fn wait_budget(tool_args: &Value) -> u64 {
    if tool_args.get("background").and_then(Value::as_bool) == Some(true) {
        return 0;
    }
    let ms = tool_args
        .get("wait_seconds")
        .and_then(Value::as_f64)
        .map_or(DEFAULT_WAIT_MS, |seconds| seconds.max(0.0) * 1000.0)
        .min(MAX_WAIT_MS);
    (ms / 1000.0).ceil() as u64
}

/// Poll a job once a second for up to `seconds`. The completed job, fetched once more
/// with its logs when `logs` is set, or `None` when it is still running by then. A
/// failed poll is retried on the next tick.
pub(super) async fn wait_job(ctx: &Ctx<'_>, id: &str, seconds: u64, logs: bool) -> Option<Value> {
    let path = |no_logs: bool| {
        ctx.ws(&format!(
            "jobs_u/get/{}?no_logs={no_logs}&no_code=true",
            enc(id)
        ))
    };
    for _ in 0..seconds {
        tokio::time::sleep(Duration::from_secs(1)).await;
        if let Ok(job) = ctx.get(&path(true)).await {
            if job["type"] == "CompletedJob" {
                return Some(match logs {
                    true => ctx.get(&path(false)).await.unwrap_or(job),
                    false => job,
                });
            }
        }
    }
    None
}

/// What the model reads for a job that outlived its wait.
pub(super) fn backgrounded_summary(id: &str, label: &str) -> String {
    format!(
        "Job {id} for \"{label}\" is taking a while and is now running in the background. \
         To inspect it, call get_run with id=\"{id}\" (or list_runs); \
         to stop it, call cancel_job with id=\"{id}\"."
    )
}

/// A job result as text: a string as it is, anything else as indented JSON.
pub(super) fn format_result(result: Option<&Value>) -> String {
    match result {
        Some(Value::String(text)) => text.clone(),
        other => pretty(other.unwrap_or(&Value::Null)),
    }
}

/// The last 4000 chars of a job's logs, or `None` when it logged nothing.
pub(super) fn format_logs(logs: Option<&str>) -> Option<&str> {
    logs.filter(|logs| !logs.trim().is_empty())
        .map(|logs| js_tail(logs, MAX_LOG_LENGTH))
}

/// A completed job as the run tools report it: outcome, result head (12k chars) and
/// logs tail.
pub(super) fn format_result_summary(job: &Value) -> String {
    let success = truthy(job.get("success"));
    let result = format_result(job.get("result"));
    format!(
        "Result ({})\n\n{}\n\nLogs:\n\n{}",
        if success { "SUCCESS" } else { "FAILED" },
        js_head(&result, MAX_RESULT_LENGTH),
        format_logs(job.get("logs").and_then(Value::as_str)).unwrap_or("No logs available"),
    )
}

/// Settle a just-queued job (`started` is the queueing call's answer) into a run
/// tool's result: wait within the tool's budget, then the result summary or the
/// background notice. `action` is `test` or `run`, `label` names the job in the notice.
pub(super) async fn finish_run(
    ctx: &Ctx<'_>,
    started: Result<String, String>,
    label: &str,
    is_flow: bool,
    action: &str,
    tool_args: &Value,
) -> ToolResult {
    let id = started.map_err(|e| format!("Failed to execute {action}: {}", api_message(&e)))?;
    let run_page = ctx
        .link(&format!("/run/{id}"))
        .map(|url| format!("\n\nRun page: {url}"))
        .unwrap_or_default();
    let Some(job) = wait_job(ctx, &id, wait_budget(tool_args), true).await else {
        return Ok(format!("{}{run_page}", backgrounded_summary(&id, label)));
    };
    let mut summary = format_result_summary(&job);
    if is_flow && !truthy(job.get("success")) {
        summary.push_str(&format!(
            "\n\nFor per-step statuses and results (subflow steps included), call get_run with id=\"{id}\"."
        ));
    }
    if ctx.reads_images() {
        summary.push_str(&image_hint(&id, job.get("result")).unwrap_or_default());
    }
    summary.push_str(&run_page);
    Ok(summary)
}

// ============================================================================
// Arguments: conformed to the schema of what is about to run, secrets minted.
// ============================================================================

const REFERENCE_PREFIXES: [&str; 3] = ["$var:", "$res:", "$jsonvar:"];

fn is_reference(value: &Value) -> bool {
    value.as_str().is_some_and(|s| {
        REFERENCE_PREFIXES
            .iter()
            .any(|prefix| s.starts_with(prefix))
    })
}

fn is_secret_prop(prop: &Value) -> bool {
    truthy(prop.get("password"))
}

fn is_file_prop(prop: &Value) -> bool {
    prop["contentEncoding"] == "base64" || prop["items"]["contentEncoding"] == "base64"
}

/// Apply `visit` to every value whose declaration matches `is_leaf`, at any depth;
/// `None` removes it. Descends on the value's shape, through every `oneOf` branch.
fn map_leaves(
    value: &Value,
    prop: Option<&Value>,
    is_leaf: fn(&Value) -> bool,
    visit: &mut dyn FnMut(&Value, &Value, &[Value]) -> Option<Value>,
    path: &mut Vec<Value>,
) -> Value {
    let items = prop.and_then(|p| p.get("items")).filter(|v| !v.is_null());
    match value {
        Value::Array(list) => Value::Array(
            list.iter()
                .enumerate()
                .map(|(i, item)| {
                    path.push(json!(i));
                    let mapped = map_leaves(item, items.or(prop), is_leaf, visit, path);
                    path.pop();
                    mapped
                })
                .collect(),
        ),
        Value::Object(map) => {
            let mut bags: Vec<&Map<String, Value>> = Vec::new();
            if let Some(properties) = prop.and_then(|p| p["properties"].as_object()) {
                bags.push(properties);
            }
            for branch in prop
                .and_then(|p| p["oneOf"].as_array())
                .into_iter()
                .flatten()
            {
                if let Some(properties) = branch["properties"].as_object() {
                    bags.push(properties);
                }
            }
            if bags.is_empty() {
                return match items {
                    Some(items) => map_leaves(value, Some(items), is_leaf, visit, path),
                    None => value.clone(),
                };
            }
            let mut result = Map::new();
            for (key, current) in map {
                let declared: Vec<&Value> = bags.iter().filter_map(|bag| bag.get(key)).collect();
                path.push(json!(key));
                if let Some(leaf) = declared.iter().find(|d| is_leaf(d)) {
                    if let Some(mapped) = visit(current, leaf, path) {
                        result.insert(key.clone(), mapped);
                    }
                } else {
                    let mut mapped = current.clone();
                    for declaration in declared {
                        mapped = map_leaves(&mapped, Some(declaration), is_leaf, visit, path);
                    }
                    result.insert(key.clone(), mapped);
                }
                path.pop();
            }
            Value::Object(result)
        }
        other => other.clone(),
    }
}

fn map_arg_leaves(
    args: &Map<String, Value>,
    schema: &Value,
    is_leaf: fn(&Value) -> bool,
    visit: &mut dyn FnMut(&Value, &Value, &[Value]) -> Option<Value>,
) -> Map<String, Value> {
    let root = json!({ "properties": schema.get("properties").filter(|p| p.is_object()).cloned().unwrap_or_else(|| json!({})) });
    match map_leaves(
        &Value::Object(args.clone()),
        Some(&root),
        is_leaf,
        visit,
        &mut Vec::new(),
    ) {
        Value::Object(map) => map,
        _ => Map::new(),
    }
}

/// `$var:` hands the job the variable's text and `$jsonvar:` the parsed value, which a
/// field that cannot hold a string needs.
fn reference_prefix(prop: &Value, value: &Value) -> &'static str {
    if value.is_string() && prop["type"] != "object" && prop["type"] != "array" {
        "$var:"
    } else {
        "$jsonvar:"
    }
}

/// Turn every sensitive argument into a reference: a literal is minted into a secret
/// variable that expires on its own, so the job's stored arguments name a secret
/// instead of holding one.
async fn process_secret_args(
    ctx: &Ctx<'_>,
    args: Map<String, Value>,
    schema: &Value,
) -> Result<Map<String, Value>, String> {
    if !schema.get("properties").is_some_and(Value::is_object) {
        return Ok(args);
    }
    let username = ctx.auth.username.split('@').next().unwrap_or_default();
    if username.is_empty() {
        return Ok(args);
    }

    let mut minted: HashMap<String, String> = HashMap::new();
    for (key, prefix, value) in secrets_to_mint(&args, schema) {
        let variable = format!(
            "u/{username}/secret_arg/{}",
            windmill_common::utils::rd_string(12)
        );
        let expires_at = (chrono::Utc::now() + chrono::Duration::days(7))
            .to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
        ctx.post(
            &ctx.ws("variables/create"),
            json!({
                "value": secret_text(prefix, &value),
                "is_secret": true,
                "path": variable,
                "description": "Ephemeral secret variable",
                "expires_at": expires_at,
            }),
        )
        .await?;
        minted.insert(key, format!("{prefix}{variable}"));
    }
    Ok(substitute_secrets(&args, schema, &minted))
}

/// The sensitive literals to mint, each keyed by its path, with the reference it becomes.
fn secrets_to_mint(
    args: &Map<String, Value>,
    schema: &Value,
) -> Vec<(String, &'static str, Value)> {
    let mut pending = Vec::new();
    map_arg_leaves(args, schema, is_secret_prop, &mut |value, prop, path| {
        let holds_secret = !value.is_null() && value != "" && !is_reference(value);
        if holds_secret {
            pending.push((
                Value::from(path).to_string(),
                reference_prefix(prop, value),
                value.clone(),
            ));
        }
        Some(value.clone())
    });
    pending
}

/// What the secret variable stores: the text for `$var:`, the JSON for `$jsonvar:`.
fn secret_text(prefix: &str, value: &Value) -> String {
    match value {
        Value::String(text) if prefix == "$var:" => text.clone(),
        other => other.to_string(),
    }
}

/// The arguments with each minted literal replaced by its reference, keyed as
/// `secrets_to_mint` keys them.
fn substitute_secrets(
    args: &Map<String, Value>,
    schema: &Value,
    minted: &HashMap<String, String>,
) -> Map<String, Value> {
    map_arg_leaves(args, schema, is_secret_prop, &mut |value, prop, path| {
        if let Some(reference) = minted.get(&Value::from(path).to_string()) {
            return Some(reference.as_str().into());
        }
        // A plain variable named for a field that cannot hold a string: its contents
        // are meant, read the way the field needs them.
        match value.as_str().and_then(|s| s.strip_prefix("$var:")) {
            Some(variable) if reference_prefix(prop, value) == "$jsonvar:" => {
                Some(format!("$jsonvar:{variable}").into())
            }
            _ => Some(value.clone()),
        }
    })
}

fn file_marker(base64: &str) -> String {
    let bytes = js_len(base64) * 3 / 4;
    if bytes < 1024 * 1024 {
        format!(
            "<file: {} KB>",
            ((bytes as f64 / 1024.0).round() as usize).max(1)
        )
    } else {
        format!("<file: {:.1} MB>", bytes as f64 / 1024.0 / 1024.0)
    }
}

/// The arguments as the model may read them back: secrets hidden, file bytes replaced
/// by their size.
fn redact_args(args: &Map<String, Value>, schema: &Value) -> Map<String, Value> {
    let secrets = map_arg_leaves(
        args,
        schema,
        is_secret_prop,
        &mut |value, _, _| match value {
            Value::Null => None,
            value if value == "" || is_reference(value) => Some(value.clone()),
            _ => Some("<hidden>".into()),
        },
    );
    let mark = |value: &Value| match value {
        Value::String(base64) => file_marker(base64).into(),
        other => other.clone(),
    };
    map_arg_leaves(
        &secrets,
        schema,
        is_file_prop,
        &mut |value, _, _| match value {
            Value::Array(files) => Some(files.iter().map(mark).collect()),
            other => Some(mark(other)),
        },
    )
}

/// Keep the arguments the schema declares, naming the rest. A schema without
/// `properties` declares nothing.
fn drop_undeclared_args(
    args: Map<String, Value>,
    schema: &Value,
) -> (Map<String, Value>, Vec<String>) {
    let properties = schema.get("properties").and_then(Value::as_object);
    let mut undeclared = Vec::new();
    let kept = args
        .into_iter()
        .filter(|(key, _)| {
            let declared = properties.is_some_and(|p| p.contains_key(key));
            if !declared {
                undeclared.push(key.clone());
            }
            declared
        })
        .collect();
    (kept, undeclared)
}

/// A field the schema disables is not the caller's to set: the run sends its default.
/// Returns the keys whose proposed value was overwritten.
fn enforce_disabled_defaults(args: &mut Map<String, Value>, schema: &Value) -> Vec<String> {
    let mut reset = Vec::new();
    for (key, prop) in schema
        .get("properties")
        .and_then(Value::as_object)
        .into_iter()
        .flatten()
    {
        let (true, Some(default)) = (truthy(prop.get("disabled")), prop.get("default")) else {
            continue;
        };
        if args.get(key).is_some_and(|proposed| proposed != default) {
            reset.push(key.clone());
        }
        args.insert(key.clone(), default.clone());
    }
    reset
}

struct Prepared {
    args: Map<String, Value>,
    /// Lines telling the model how what ran differs from what it proposed.
    notes: Vec<String>,
}

fn plural<'a>(keys: &[String], one: &'a str, many: &'a str) -> &'a str {
    if keys.len() > 1 {
        many
    } else {
        one
    }
}

/// The arguments a run carries, from the ones proposed. `schema` is the input schema
/// of the version about to run; `None` when it is unknown, which conforms nothing.
/// `Err` is the message the tool returns when a secret could not be stored.
async fn prepare_args(
    ctx: &Ctx<'_>,
    path: &str,
    proposed: Map<String, Value>,
    schema: Option<&Value>,
    schema_noun: &str,
) -> Result<Prepared, String> {
    let Some(schema) = schema else {
        return Ok(Prepared { args: proposed, notes: Vec::new() });
    };
    let (mut args, undeclared) = drop_undeclared_args(proposed.clone(), schema);
    let reset = enforce_disabled_defaults(&mut args, schema);
    let args = process_secret_args(ctx, args, schema).await.map_err(|e| {
        format!(
            "Failed to store the sensitive arguments of \"{path}\": {}",
            api_message(&e)
        )
    })?;

    let mut notes = Vec::new();
    let redacted = redact_args(&args, schema);
    if redacted != proposed {
        let json = Value::Object(redacted).to_string();
        notes.push(if js_len(&json) > MAX_SUBMITTED_ARGS_LENGTH {
            format!(
                "Ran with arguments: {}... (truncated)",
                js_head(&json, MAX_SUBMITTED_ARGS_LENGTH)
            )
        } else {
            format!("Ran with arguments: {json}")
        });
    }
    if !reset.is_empty() {
        notes.push(format!(
            "The {schema_noun} schema disables {}, so the run used {} rather than the proposed {}. Do not propose {} again.",
            reset.join(", "),
            plural(&reset, "its default", "their defaults"),
            plural(&reset, "value", "values"),
            plural(&reset, "it", "them"),
        ));
    }
    if !undeclared.is_empty() {
        notes.push(format!(
            "The {schema_noun} schema does not declare {}, so {} not sent. Re-read the input schema and use the arguments it declares.",
            undeclared.join(", "),
            plural(&undeclared, "it was", "they were"),
        ));
    }
    Ok(Prepared { args, notes })
}

fn proposed_args(tool_args: &Value) -> Map<String, Value> {
    tool_args
        .get("args")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default()
}

fn has_properties(schema: Option<&Value>) -> bool {
    schema
        .and_then(|s| s.get("properties"))
        .and_then(Value::as_object)
        .is_some_and(|p| !p.is_empty())
}

/// The input schema a test run conforms its arguments to: the stored one where it
/// declares fields and speaks for the entrypoint about to run, else inferred from the
/// code. `None` when this build has no parser for the language.
fn schema_for_test_run(
    w_id: &str,
    language: &str,
    content: &str,
    stored: Option<Value>,
    entrypoint: Option<&str>,
) -> Option<Value> {
    if entrypoint.is_none() && has_properties(stored.as_ref()) {
        return stored;
    }
    infer_script_schema(w_id, language, content, None, entrypoint)
}

async fn conclude(
    ctx: &Ctx<'_>,
    tool_args: &Value,
    mut notes: Vec<String>,
    started: Result<String, String>,
    label: &str,
    is_flow: bool,
    action: &str,
) -> ToolResult {
    notes.push(finish_run(ctx, started, label, is_flow, action, tool_args).await?);
    Ok(notes.join("\n"))
}

// ============================================================================
// Scripts and flows
// ============================================================================

/// What a run tool runs, resolved once and queued later with the final arguments: the
/// chat shows its argument form in between, and the run has to be the version the form
/// was shown for.
#[derive(Serialize, Deserialize, Clone)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub(crate) enum RunTarget {
    ScriptPreview {
        path: Option<String>,
        language: String,
        content: String,
        /// A flow's preprocessor, which takes the arguments of its own entrypoint.
        preprocessor: bool,
    },
    ScriptByPath {
        path: String,
    },
    FlowByPath {
        path: String,
        /// A chat-enabled flow is refused without a conversation, and a run is its own.
        chat_enabled: bool,
    },
    FlowPreview {
        path: String,
        value: Value,
        /// The conversation the caller named.
        memory_id: Option<String>,
        /// Without one, a chat-enabled flow's test run is a conversation of its own.
        fresh_conversation: bool,
    },
    /// A saved AI agent, as its own page runs it.
    Agent {
        path: String,
        memory_id: Option<String>,
    },
    /// An AI agent or AI decision step, run alone as a one-step flow preview of `flow_path`.
    Step {
        flow_path: String,
        step: Value,
    },
    AppRunnable {
        app_path: String,
        key: String,
        runnable: Value,
    },
    DatatableSql {
        datatable: String,
        sql: String,
        role: Option<String>,
    },
}

/// Queue `target` with `args` and answer the job id, or the server's own message.
pub(super) async fn start_run(
    ctx: &Ctx<'_>,
    target: &RunTarget,
    args: Map<String, Value>,
    form_keys: &[String],
) -> Result<String, String> {
    let message = |e: String| api_message(&e).to_string();
    match target {
        RunTarget::ScriptPreview { path, language, content, preprocessor } => {
            let mut with_entrypoint = Map::new();
            if *preprocessor {
                with_entrypoint.insert("_ENTRYPOINT_OVERRIDE".into(), "preprocessor".into());
            }
            with_entrypoint.extend(args);
            run_script_preview(
                ctx,
                path.as_deref(),
                language,
                content,
                Value::Object(with_entrypoint),
            )
            .await
            .map_err(message)
        }
        // The arguments fill the main input schema; a preprocessor would take them for a
        // trigger event.
        RunTarget::ScriptByPath { path } => ctx
            .post(
                &ctx.ws(&format!(
                    "jobs/run/p/{}?skip_preprocessor=true",
                    path_enc(path)
                )),
                Value::Object(args),
            )
            .await
            .map(job_id)
            .map_err(message),
        RunTarget::FlowByPath { path, chat_enabled } => {
            let memory_id = if *chat_enabled {
                format!("&memory_id={}", uuid::Uuid::new_v4())
            } else {
                String::new()
            };
            ctx.post(
                &ctx.ws(&format!(
                    "jobs/run/f/{}?skip_preprocessor=true{memory_id}",
                    path_enc(path)
                )),
                Value::Object(args),
            )
            .await
            .map(job_id)
            .map_err(message)
        }
        RunTarget::FlowPreview { path, value, memory_id, fresh_conversation } => {
            let memory_id = memory_id.clone().or_else(|| {
                (*fresh_conversation && truthy(value.get("chat_input_enabled")))
                    .then(|| uuid::Uuid::new_v4().to_string())
            });
            run_flow_preview(
                ctx,
                Some(path),
                value,
                Value::Object(args),
                memory_id.as_deref(),
            )
            .await
            .map_err(message)
        }
        RunTarget::Agent { path, memory_id } => {
            let query = memory_id
                .as_ref()
                .map(|id| format!("?memory_id={}", enc(id)))
                .unwrap_or_default();
            ctx.post(
                &ctx.ws(&format!("jobs/run/agent/{}{query}", path_enc(path))),
                Value::Object(args),
            )
            .await
            .map(job_id)
            .map_err(message)
        }
        RunTarget::Step { flow_path, step } => {
            let mut step = step.clone();
            let value = &mut step["value"];
            if value["type"] == "aiagent" {
                *value = migrated_agent_value(value);
                value["input_transforms"] = Value::Object(agent_test_transforms(
                    value.get("input_transforms"),
                    &args,
                    form_keys,
                ));
                // After the inputs are wired: a linked agent's draft brings its own brain
                // and tools, and the step's run inputs stay on top.
                with_agent_drafts(ctx, &mut step).await?;
            } else {
                // The inputs given here override the step's own, so a state that reads an
                // earlier step can be passed directly.
                let mut transforms = value["input_transforms"]
                    .as_object()
                    .cloned()
                    .unwrap_or_default();
                for key in args.keys() {
                    transforms.insert(
                        key.clone(),
                        json!({ "type": "javascript", "expr": format!("flow_input.{key}") }),
                    );
                }
                value["input_transforms"] = Value::Object(transforms);
            }
            let preview = json!({ "modules": [step] });
            run_flow_preview(ctx, Some(flow_path), &preview, Value::Object(args), None)
                .await
                .map_err(message)
        }
        RunTarget::AppRunnable { app_path, key, runnable } => {
            let body =
                super::apps::execute_component_body(app_path, key, runnable, &Value::Object(args));
            ctx.request(
                "POST",
                &ctx.ws(&format!("apps_u/execute_component/{}", path_enc(app_path))),
                Some(body),
            )
            .await
            .map(|id| id.trim().trim_matches('"').to_string())
            .map_err(message)
        }
        RunTarget::DatatableSql { datatable, sql, role } => {
            let database = match role {
                None => format!("datatable://{datatable}"),
                // A stored name holding a `?` is read whole by the server, so a role
                // cannot follow it.
                Some(role) if datatable.contains('?') => {
                    return Err(format!("Data table '{datatable}' has a '?' in its name, so it can only be used here as its default role. Rename it to connect as role '{role}'."));
                }
                Some(role) => format!("datatable://{datatable}?role={role}"),
            };
            run_script_preview(
                ctx,
                None,
                "postgresql",
                sql,
                json!({ "database": database }),
            )
            .await
            .map_err(message)
        }
    }
}

/// A run tool's target, and what its argument form shows for it.
#[derive(Serialize)]
pub(super) struct Resolved {
    pub target: RunTarget,
    /// The input schema stored with what will run; `None` when it has none. The chat
    /// infers a missing one with the editor's parsers, MCP with the backend's.
    pub schema: Option<Value>,
    pub code: Option<String>,
    pub lang: Option<String>,
    pub summary: Option<String>,
    /// `script` or `flow`: the kind of job the run queues.
    pub runnable_kind: &'static str,
    pub start_message: String,
    /// The item's deployed page is a conversation rather than a run form.
    pub conversational: bool,
    /// For a step: the module, whose form an agent step builds from its own inputs.
    pub module: Option<Value>,
}

/// A run tool called by the chat, in its phases; by MCP, resolved and run here.
pub(super) async fn run_tool(
    ctx: &Ctx<'_>,
    tool_args: &Value,
    resolved: impl std::future::Future<Output = Result<Resolved, String>>,
    mcp: impl AsyncFnOnce(Resolved) -> ToolResult,
) -> ToolResult {
    match ctx.chat.and_then(|chat| chat.run.as_ref()) {
        Some(RunPhase::Prepare) => Ok(serde_json::to_string(&resolved.await?).unwrap_or_default()),
        Some(RunPhase::Start { target, args, form_keys }) => {
            let target = match target {
                Some(target) => target.clone(),
                None => resolved.await?.target,
            };
            let args = if target_takes_tool_args(&target) && args.is_empty() {
                proposed_args(tool_args)
            } else {
                args.clone()
            };
            start_run(ctx, &target, args, form_keys).await
        }
        None => mcp(resolved.await?).await,
    }
}

/// A run with no argument form takes the tool's own `args`.
fn target_takes_tool_args(target: &RunTarget) -> bool {
    matches!(
        target,
        RunTarget::AppRunnable { .. } | RunTarget::DatatableSql { .. }
    )
}

/// MCP's run of a resolved target: arguments conformed and secrets minted here, as no
/// form stands in front of them, then the job awaited within the tool's budget.
async fn run_resolved(
    ctx: &Ctx<'_>,
    tool_args: &Value,
    path: &str,
    resolved: Resolved,
    schema_noun: &str,
    label: &str,
    action: &str,
) -> ToolResult {
    let proposed = proposed_args(tool_args);
    run_resolved_with(
        ctx,
        tool_args,
        path,
        resolved,
        proposed,
        schema_noun,
        label,
        action,
    )
    .await
}

#[allow(clippy::too_many_arguments)]
async fn run_resolved_with(
    ctx: &Ctx<'_>,
    tool_args: &Value,
    path: &str,
    resolved: Resolved,
    proposed: Map<String, Value>,
    schema_noun: &str,
    label: &str,
    action: &str,
) -> ToolResult {
    let schema = resolved.schema;
    let prepared = match prepare_args(ctx, path, proposed, schema.as_ref(), schema_noun).await {
        Ok(prepared) => prepared,
        Err(message) => return Ok(message),
    };
    let started = start_run(
        ctx,
        &resolved.target,
        prepared.args,
        &form_keys(schema.as_ref()),
    )
    .await;
    conclude(
        ctx,
        tool_args,
        prepared.notes,
        started,
        label,
        resolved.runnable_kind == "flow",
        action,
    )
    .await
}

fn form_keys(schema: Option<&Value>) -> Vec<String> {
    schema
        .and_then(|s| s["properties"].as_object())
        .map(|p| p.keys().cloned().collect())
        .unwrap_or_default()
}

async fn resolve_test_script(ctx: &Ctx<'_>, path: &str) -> Result<Resolved, String> {
    let script = load_script_to_run(ctx, path).await?;
    Ok(Resolved {
        schema: script.schema,
        code: Some(script.content.clone()),
        lang: Some(script.language.clone()),
        summary: script.summary,
        runnable_kind: "script",
        start_message: format!("Running test for script \"{path}\"..."),
        conversational: false,
        module: None,
        target: RunTarget::ScriptPreview {
            path: Some(path.to_string()),
            language: script.language,
            content: script.content,
            preprocessor: false,
        },
    })
}

async fn test_run_script(ctx: &Ctx<'_>, args: &Value) -> ToolResult {
    let path = str_arg(args, "path")?;
    run_tool(
        ctx,
        args,
        resolve_test_script(ctx, path),
        async |mut resolved: Resolved| {
            let (code, lang) = (resolved.code.clone(), resolved.lang.clone());
            resolved.schema = schema_for_test_run(
                ctx.w_id,
                &lang.unwrap_or_default(),
                &code.unwrap_or_default(),
                resolved.schema,
                None,
            );
            run_resolved(ctx, args, path, resolved, "script", path, "test").await
        },
    )
    .await
}

fn resolve_code(args: &Value) -> Result<Resolved, String> {
    let code = str_arg(args, "code")?;
    let language = opt_str_arg(args, "language").unwrap_or("bun");
    Ok(Resolved {
        schema: None,
        code: Some(code.to_string()),
        lang: Some(language.to_string()),
        summary: None,
        runnable_kind: "script",
        start_message: "Running code...".to_string(),
        conversational: false,
        module: None,
        target: RunTarget::ScriptPreview {
            path: None,
            language: language.to_string(),
            content: code.to_string(),
            preprocessor: false,
        },
    })
}

/// Code run as a preview job with no item behind it.
async fn test_run_code(ctx: &Ctx<'_>, args: &Value) -> ToolResult {
    run_tool(
        ctx,
        args,
        async { resolve_code(args) },
        async |resolved: Resolved| {
            let (code, lang) = (
                resolved.code.clone().unwrap_or_default(),
                resolved.lang.clone().unwrap_or_default(),
            );
            let schema = infer_script_schema(ctx.w_id, &lang, &code, None, None);
            let prepared =
                match prepare_args(ctx, "code", proposed_args(args), schema.as_ref(), "code").await
                {
                    Ok(prepared) => prepared,
                    Err(message) => return Ok(message),
                };
            let started = start_run(
                ctx,
                &resolved.target,
                prepared.args,
                &form_keys(schema.as_ref()),
            )
            .await;
            if started.is_ok() {
                windmill_common::feature_usage::log_feature_usage(
                    "code_mode",
                    "program_run",
                    &lang,
                );
            }
            conclude(ctx, args, prepared.notes, started, "code", false, "test").await
        },
    )
    .await
}

/// `run_script` and `run_flow`: the deployed item, whatever draft sits on top of it.
async fn resolve_deployed(ctx: &Ctx<'_>, path: &str, is_flow: bool) -> Result<Resolved, String> {
    let get = if is_flow {
        "flows/get"
    } else {
        "scripts/get/p"
    };
    let item = ctx
        .get(&ctx.ws(&format!("{get}/{}", path_enc(path))))
        .await?;
    let chat_enabled = is_flow && truthy(item["value"].get("chat_input_enabled"));
    Ok(Resolved {
        schema: Some(
            item.get("schema")
                .filter(|s| !s.is_null())
                .cloned()
                .unwrap_or_else(|| json!({})),
        ),
        code: None,
        lang: None,
        summary: item
            .get("summary")
            .and_then(Value::as_str)
            .map(String::from),
        runnable_kind: if is_flow { "flow" } else { "script" },
        start_message: format!("Running \"{path}\"..."),
        conversational: chat_enabled,
        module: None,
        target: if is_flow {
            RunTarget::FlowByPath { path: path.to_string(), chat_enabled }
        } else {
            RunTarget::ScriptByPath { path: path.to_string() }
        },
    })
}

async fn run_deployed(ctx: &Ctx<'_>, args: &Value, is_flow: bool) -> ToolResult {
    let path = str_arg(args, "path")?;
    run_tool(
        ctx,
        args,
        resolve_deployed(ctx, path, is_flow),
        async |resolved| run_resolved(ctx, args, path, resolved, "deployed", path, "run").await,
    )
    .await
}

/// The flow value a preview runs, from a loaded `{value, schema, groups}`.
fn flow_preview_value(flow: &Value) -> Value {
    let mut value = flow.get("value").cloned().unwrap_or_else(|| json!({}));
    if let (Some(groups), Some(map)) = (flow.get("groups"), value.as_object_mut()) {
        if groups.is_null() {
            map.shift_remove("groups");
        } else {
            map.insert("groups".into(), groups.clone());
        }
    }
    value
}

async fn resolve_test_flow(
    ctx: &Ctx<'_>,
    path: &str,
    memory_id: Option<&str>,
) -> Result<Resolved, String> {
    if memory_id.is_some_and(|id| id.len() != 36 || uuid::Uuid::parse_str(id).is_err()) {
        return Err("memory_id must be a UUID".to_string());
    }
    let flow = load_flow(ctx, path).await?;
    Ok(Resolved {
        schema: Some(
            flow.flow
                .get("schema")
                .filter(|s| !s.is_null())
                .cloned()
                .unwrap_or_else(|| json!({})),
        ),
        code: None,
        lang: None,
        summary: flow.summary.clone(),
        runnable_kind: "flow",
        start_message: format!("Starting flow test run for \"{path}\"..."),
        conversational: false,
        module: None,
        // The server refuses a chat-enabled flow's run without a conversation; a test run
        // is one of its own unless the caller names another.
        target: RunTarget::FlowPreview {
            path: path.to_string(),
            value: flow_preview_value(&flow.flow),
            memory_id: memory_id.map(String::from),
            fresh_conversation: true,
        },
    })
}

async fn test_run_flow(ctx: &Ctx<'_>, args: &Value) -> ToolResult {
    let path = str_arg(args, "path")?;
    let memory_id = opt_str_arg(args, "memory_id");
    run_tool(
        ctx,
        args,
        resolve_test_flow(ctx, path, memory_id),
        async |resolved| run_resolved(ctx, args, path, resolved, "flow", path, "test").await,
    )
    .await
}

// ============================================================================
// Saved AI agents
// ============================================================================

/// What a run of an agent takes, as its editor's chat declares it.
fn agent_run_schema() -> Value {
    json!({
        "type": "object",
        "properties": {
            "user_message": { "type": "string", "description": "Message from user" },
            "user_attachments": {
                "type": "array",
                "items": { "type": "object", "resourceType": "s3object" },
                "description": "Images or PDFs for the agent to read"
            }
        },
        "required": ["user_message"]
    })
}

fn agent_memory_id(args: &Value) -> Result<Option<&str>, String> {
    let memory_id = opt_str_arg(args, "memory_id");
    if memory_id.is_some_and(|id| id.len() != 36 || uuid::Uuid::parse_str(id).is_err()) {
        return Err("memory_id must be a UUID".to_string());
    }
    Ok(memory_id)
}

/// The agent a test runs, as `(configuration, description)`: the user's draft when there is
/// one, else the deployed resource. Refuses a path holding some other kind of resource.
async fn load_agent_for_test(ctx: &Ctx<'_>, path: &str) -> Result<(Value, Value), String> {
    let draft = get_draft(ctx, "resource", path).await?.map(|d| d.value);
    // A draft records its type only when nothing is deployed at its path.
    let (resource_type, config, description) = match draft {
        Some(draft) if draft.get("resource_type").is_some() => (
            draft["resource_type"].clone(),
            draft["args"].clone(),
            draft["description"].clone(),
        ),
        draft => {
            let deployed = ctx
                .get(&ctx.ws(&format!("resources/get/{}", path_enc(path))))
                .await?;
            let (config, description) = match draft {
                Some(draft) => (draft["args"].clone(), draft["description"].clone()),
                None => (deployed["value"].clone(), deployed["description"].clone()),
            };
            (deployed["resource_type"].clone(), config, description)
        }
    };
    let resource_type = resource_type.as_str().unwrap_or_default();
    if resource_type != "ai_agent" {
        return Err(format!(
            "\"{path}\" is a {resource_type} resource, not an AI agent."
        ));
    }
    Ok((config, description))
}

fn agent_resolved(
    target: RunTarget,
    description: &Value,
    start_message: String,
    conversational: bool,
) -> Resolved {
    Resolved {
        target,
        schema: Some(agent_run_schema()),
        code: None,
        lang: None,
        summary: description.as_str().map(String::from),
        runnable_kind: "flow",
        start_message,
        conversational,
        module: None,
    }
}

async fn resolve_test_agent(
    ctx: &Ctx<'_>,
    path: &str,
    memory_id: Option<&str>,
) -> Result<Resolved, String> {
    let (mut config, description) = load_agent_for_test(ctx, path).await?;
    // Who the agent runs as and who may ask it in Slack, not inputs: a test runs as its caller.
    if let Some(map) = config.as_object_mut() {
        for key in ["on_behalf_of", "run_on_behalf_of", "slack_anyone"] {
            map.remove(key);
        }
    }
    // The run the agent editor's chat makes of its draft, which keeps none of the inputs a flow
    // step supplies (`agentChatFlow`).
    let flow = crate::ai_evals::run::config_to_draft(config)
        .and_then(|config| {
            crate::agent_runs::agent_step_flow(
                &config,
                crate::agent_runs::AGENT_NODE_ID,
                true,
                &["memory_id", "previous_messages", "enabled_tools"],
            )
        })
        .map_err(|e| e.to_string())?;
    let target = RunTarget::FlowPreview {
        // Filed where the agent editor's chat files its conversations.
        path: format!("{path}.chat"),
        value: serde_json::to_value(flow).map_err(|e| e.to_string())?,
        memory_id: Some(
            memory_id
                .map(String::from)
                .unwrap_or_else(|| uuid::Uuid::new_v4().to_string()),
        ),
        fresh_conversation: false,
    };
    Ok(agent_resolved(
        target,
        &description,
        format!("Starting agent test run for \"{path}\"..."),
        false,
    ))
}

async fn test_run_agent(ctx: &Ctx<'_>, args: &Value) -> ToolResult {
    let path = str_arg(args, "path")?;
    let memory_id = agent_memory_id(args)?;
    run_tool(
        ctx,
        args,
        resolve_test_agent(ctx, path, memory_id),
        async |resolved| run_resolved(ctx, args, path, resolved, "agent", path, "test").await,
    )
    .await
}

async fn resolve_agent(
    ctx: &Ctx<'_>,
    path: &str,
    memory_id: Option<&str>,
) -> Result<Resolved, String> {
    let agent = ctx
        .get(&ctx.ws(&format!("resources/get/{}", path_enc(path))))
        .await?;
    let resource_type = agent["resource_type"].as_str().unwrap_or_default();
    if resource_type != "ai_agent" {
        return Err(format!(
            "\"{path}\" is a {resource_type} resource, not an AI agent."
        ));
    }
    let target =
        RunTarget::Agent { path: path.to_string(), memory_id: memory_id.map(String::from) };
    // A turn of a conversation stays on the card: the agent's page starts one of its own.
    Ok(agent_resolved(
        target,
        &agent["description"],
        format!("Running agent \"{path}\"..."),
        memory_id.is_some(),
    ))
}

async fn run_agent(ctx: &Ctx<'_>, args: &Value) -> ToolResult {
    let path = str_arg(args, "path")?;
    let memory_id = agent_memory_id(args)?;
    run_tool(
        ctx,
        args,
        resolve_agent(ctx, path, memory_id),
        async |resolved| run_resolved(ctx, args, path, resolved, "agent", path, "run").await,
    )
    .await
}

// ============================================================================
// One step of a flow
// ============================================================================

fn modules_of<'a>(value: &'a Value, key: &str) -> impl Iterator<Item = &'a Value> {
    value[key].as_array().into_iter().flatten()
}

/// The modules nested directly under one: loop bodies, branches, and an agent's
/// flow-module tools.
fn child_modules(module: &Value, with_tools: bool) -> Vec<&Value> {
    let value = &module["value"];
    let branches = || modules_of(value, "branches").flat_map(|b| modules_of(b, "modules"));
    match value["type"].as_str() {
        Some("forloopflow" | "whileloopflow") => modules_of(value, "modules").collect(),
        Some("branchall") => branches().collect(),
        Some("trycatch") => modules_of(value, "try")
            .chain(modules_of(value, "catch"))
            .collect(),
        Some("branchone") => branches().chain(modules_of(value, "default")).collect(),
        Some("aiagent") if with_tools => modules_of(value, "tools")
            .filter(|tool| {
                matches!(tool["value"].get("tool_type"), None | Some(Value::Null))
                    || tool["value"]["tool_type"] == "flowmodule"
            })
            .collect(),
        _ => Vec::new(),
    }
}

fn find_in_modules<'a>(modules: Vec<&'a Value>, id: &str) -> Option<&'a Value> {
    modules.into_iter().find_map(|module| {
        if module["id"] == id {
            Some(module)
        } else {
            find_in_modules(child_modules(module, true), id)
        }
    })
}

fn find_module<'a>(flow: &'a Value, id: &str) -> Option<&'a Value> {
    ["failure_module", "preprocessor_module"]
        .iter()
        .map(|key| &flow[*key])
        .find(|module| module["id"] == id)
        .or_else(|| find_in_modules(modules_of(flow, "modules").collect(), id))
}

fn available_step_ids(flow: &Value) -> String {
    fn collect<'a>(modules: Vec<&'a Value>, ids: &mut Vec<&'a str>) {
        for module in modules {
            ids.extend(module["id"].as_str());
            collect(child_modules(module, false), ids);
        }
    }
    let mut ids = Vec::new();
    collect(modules_of(flow, "modules").collect(), &mut ids);
    ids.extend(flow["preprocessor_module"]["id"].as_str());
    ids.extend(flow["failure_module"]["id"].as_str());
    let mut seen = Vec::new();
    for id in ids {
        if !seen.contains(&id) {
            seen.push(id);
        }
    }
    seen.join(", ")
}

/// The agent form's rows in its own order: key, whether an agent always has it, and
/// the value a run cannot tell apart from an absent key.
fn agent_fields() -> [(&'static str, bool, Option<Value>); 16] {
    [
        ("provider", true, None),
        ("temperature", false, None),
        ("max_completion_tokens", false, None),
        ("user_message", true, None),
        ("system_prompt", true, None),
        ("memory", false, Some(json!({ "kind": "off" }))),
        ("memory_id", false, Some(json!(""))),
        ("previous_messages", false, Some(json!([]))),
        ("user_attachments", false, Some(json!([]))),
        ("enabled_tools", false, None),
        ("max_iterations", false, Some(json!(10))),
        ("output_type", false, Some(json!("text"))),
        ("output_schema", false, None),
        ("streaming", false, Some(json!(true))),
        ("model", false, Some(json!(""))),
        ("reasoning_effort", false, Some(json!(""))),
    ]
}

/// The inputs a step linked to a saved agent supplies itself; the rest is the agent's.
const AGENT_FLOW_LOCAL_KEYS: [&str; 5] = [
    "user_message",
    "user_attachments",
    "enabled_tools",
    "memory_id",
    "previous_messages",
];
const AGENT_HISTORY_KEYS: [&str; 2] = ["memory_id", "previous_messages"];
/// A linked step's overrides of what its agent saved; an unlinked step has no such inputs.
const AGENT_OVERRIDE_KEYS: [&str; 2] = ["model", "reasoning_effort"];

/// Older spellings of two agent inputs, read as the current ones.
fn migrate_agent_transforms(transforms: &mut Map<String, Value>) {
    if !transforms.contains_key("user_attachments") {
        if let Some(images) = transforms.shift_remove("user_images") {
            transforms.insert("user_attachments".into(), images);
        }
    }
    if transforms.contains_key("memory") {
        return;
    }
    let Some(legacy) = transforms.get("messages_context_length").cloned() else {
        return;
    };
    if legacy.is_null() {
        return;
    }
    match legacy["type"].as_str() {
        Some("static") => {
            let length = legacy.get("value").filter(|v| !v.is_null()).cloned();
            transforms.insert(
                "memory".into(),
                json!({ "type": "static", "value": { "kind": "auto", "context_length": length.unwrap_or(json!(0)) } }),
            );
        }
        Some("javascript") => {
            let expr = legacy["expr"].as_str().unwrap_or("undefined");
            transforms.insert(
                "memory".into(),
                json!({ "type": "javascript", "expr": format!("{{ kind: 'auto', context_length: {expr} }}") }),
            );
        }
        _ => {}
    }
    transforms.shift_remove("messages_context_length");
}

/// The inputs a test run of an agent step takes, in the agent form's order, and the
/// values the step itself configures for them. A row is one the step sets, an agent
/// always has, or the caller proposed.
fn agent_step_form(
    module_value: &Value,
    proposed: &Map<String, Value>,
) -> (Vec<String>, Map<String, Value>) {
    let transforms = module_value.get("input_transforms");
    let linked = truthy(module_value.get("agent"));
    let mut keys = Vec::new();
    let mut args = Map::new();
    for (key, core, implicit) in agent_fields() {
        let override_key = AGENT_OVERRIDE_KEYS.contains(&key);
        let applies = if linked {
            override_key || AGENT_FLOW_LOCAL_KEYS.contains(&key)
        } else {
            !override_key
        };
        if !applies {
            continue;
        }
        let transform = transforms.and_then(|t| t.get(key));
        let is_set = core
            || match transform.and_then(|t| t["type"].as_str()) {
                Some("javascript") => truthy(transform.and_then(|t| t.get("expr"))),
                Some("ai") => true,
                _ => transform
                    .filter(|t| t.is_object())
                    .and_then(|t| t.get("value"))
                    .is_some_and(|value| !value.is_null() && Some(value) != implicit.as_ref()),
            };
        if !is_set && !proposed.contains_key(key) {
            continue;
        }
        keys.push(key.to_string());
        // ponytail: only a static input opens on its value. An expression is evaluated by
        // the session with no flow input or earlier results, so all but a literal one
        // reads as unset there too; evaluate it here if literal expressions matter.
        if let Some(value) = transform
            .filter(|t| t["type"] == "static")
            .and_then(|t| t.get("value"))
        {
            args.insert(key.to_string(), value.clone());
        }
    }
    for (key, value) in proposed {
        args.insert(key.clone(), value.clone());
    }
    // An absent `enabled_tools` runs every tool and `[]` none, and the row is fed from
    // the run's arguments either way.
    if keys.iter().any(|key| key == "enabled_tools")
        && args.get("enabled_tools").is_none_or(Value::is_null)
    {
        args.insert("enabled_tools".into(), json!([]));
    }
    (keys, args)
}

/// The input transforms a one-off test of an agent step runs with: each form key fed
/// from `flow_input`, over the step's own. A blank history input is unset.
fn agent_test_transforms(
    step: Option<&Value>,
    args: &Map<String, Value>,
    form_keys: &[String],
) -> Map<String, Value> {
    let kept = |key: &str| {
        let blank = match args.get(key) {
            None | Some(Value::Null) => true,
            Some(Value::String(s)) => s.is_empty(),
            Some(Value::Array(a)) => a.is_empty(),
            Some(_) => false,
        };
        !AGENT_HISTORY_KEYS.contains(&key) || !blank
    };
    let mut out: Map<String, Value> = step
        .and_then(Value::as_object)
        .into_iter()
        .flatten()
        .filter(|(key, _)| kept(key))
        .map(|(key, transform)| (key.clone(), transform.clone()))
        .collect();
    for key in form_keys.iter().filter(|key| kept(key)) {
        out.insert(
            key.clone(),
            json!({ "type": "javascript", "expr": format!("flow_input.{key}") }),
        );
    }
    out
}

fn linked_agent_paths(module: &Value, paths: &mut Vec<String>) {
    let value = &module["value"];
    if value["type"] != "aiagent" {
        return;
    }
    if let Some(agent) = value["agent"].as_str().filter(|a| !a.is_empty()) {
        let path = normalize_agent_ref(agent).to_string();
        if !paths.contains(&path) {
            paths.push(path);
        }
    }
    for tool in modules_of(value, "tools") {
        linked_agent_paths(tool, paths);
    }
}

/// Inline the drafts of the linked agents in `module` and its tools. A draft's own tools are left
/// as they are: two drafts linking each other would otherwise expand without end. The flow editor's
/// `inlineAgentDrafts` swaps only the links the flow itself has, too.
fn inline_agent_draft(module: &mut Value, drafts: &HashMap<String, Value>) {
    if inline_one_agent_draft(module, drafts) {
        return;
    }
    if let Some(tools) = module["value"]
        .get_mut("tools")
        .and_then(Value::as_array_mut)
    {
        for tool in tools {
            inline_agent_draft(tool, drafts);
        }
    }
}

/// Replace `module`, when it links an agent that has a draft, with the step the draft would run
/// as. Returns whether it did.
pub(crate) fn inline_one_agent_draft(module: &mut Value, drafts: &HashMap<String, Value>) -> bool {
    let value = &mut module["value"];
    if value["type"] != "aiagent" {
        return false;
    }
    let draft = value["agent"]
        .as_str()
        .and_then(|agent| drafts.get(normalize_agent_ref(agent)));
    let (Some(draft), Some(map)) = (draft, value.as_object_mut()) else {
        return false;
    };
    map.shift_remove("agent");
    let mut transforms = Map::new();
    for (key, arg) in draft.as_object().into_iter().flatten() {
        if key != "tools" && !AGENT_HISTORY_KEYS.contains(&key.as_str()) {
            transforms.insert(key.clone(), json!({ "type": "static", "value": arg }));
        }
    }
    // A per-user MCP server reaches the step in an input of its own, as in `inlineAgentDraft`.
    let mcp_inputs: Vec<&str> = draft["tools"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|t| t["value"]["input"].as_str())
        .collect();
    for key in AGENT_FLOW_LOCAL_KEYS
        .into_iter()
        .chain(AGENT_OVERRIDE_KEYS)
        .chain(mcp_inputs)
    {
        if let Some(own) = map
            .get("input_transforms")
            .and_then(|t| t.get(key))
            .filter(|t| truthy(Some(t)))
        {
            transforms.insert(key.to_string(), own.clone());
        }
    }
    map.insert(
        "tools".into(),
        draft
            .get("tools")
            .filter(|t| !t.is_null())
            .cloned()
            .unwrap_or_else(|| json!([])),
    );
    map.insert("input_transforms".into(), Value::Object(transforms));
    true
}

/// Replace every linked agent that has an unsaved draft with the draft's own
/// configuration, so the test runs what the agent editor shows.
async fn with_agent_drafts(ctx: &Ctx<'_>, module: &mut Value) -> Result<(), String> {
    let mut paths = Vec::new();
    linked_agent_paths(module, &mut paths);
    let mut drafts = HashMap::new();
    for path in paths {
        let route = ctx.ws(&format!("resources/get/{}?get_draft=true", path_enc(&path)));
        match ctx.get(&route).await {
            Ok(resource) => {
                // Only an agent's draft may stand in: a link can name any resource, and a draft of
                // a database resource would inline its credentials into the run.
                let draft = resource.get("draft").filter(|d| !d.is_null()).filter(|d| {
                    d.get("resource_type").unwrap_or(&resource["resource_type"]) == "ai_agent"
                });
                if let Some(draft) = draft {
                    drafts.insert(
                        path,
                        draft.get("args").cloned().unwrap_or_else(|| json!({})),
                    );
                }
            }
            // A deleted or unreadable agent is an ordinary state of a link: the step
            // then runs against whatever is deployed.
            Err(e) if ["401", "403", "404"].iter().any(|s| e.starts_with(s)) => {}
            Err(e) => return Err(format!("Could not load the agent {path}: {e}")),
        }
    }
    inline_agent_draft(module, &drafts);
    Ok(())
}

async fn resolve_step(ctx: &Ctx<'_>, path: &str, step_id: &str) -> Result<Resolved, String> {
    let flow_value = flow_preview_value(&load_flow(ctx, path).await?.flow);
    let Some(module) = find_module(&flow_value, step_id).cloned() else {
        let mut patch = Map::new();
        patch.insert(
            "content".into(),
            json!(format!("Step \"{step_id}\" not found in flow")),
        );
        patch.insert(
            "error".into(),
            json!(format!(
                "Step with id \"{step_id}\" does not exist in the current flow"
            )),
        );
        ctx.effect(Effect::Status(patch));
        return Err(format!(
            "Step with id \"{step_id}\" not found in flow. Available steps: {}",
            available_step_ids(&flow_value)
        ));
    };
    let value = &module["value"];
    let module_type = value["type"].as_str().unwrap_or_default();
    let text = |key: &str| value[key].as_str().unwrap_or_default().to_string();
    let preprocessor = module["id"] == "preprocessor";
    let step = |runnable_kind, start_message: String, schema, code, lang, target| Resolved {
        schema,
        code,
        lang,
        summary: None,
        runnable_kind,
        start_message,
        conversational: false,
        module: Some(module.clone()),
        target,
    };
    Ok(match module_type {
        "rawscript" => step(
            "script",
            format!("Starting test run of step \"{step_id}\"..."),
            None,
            Some(text("content")),
            Some(text("language")),
            RunTarget::ScriptPreview {
                path: None,
                language: text("language"),
                content: text("content"),
                preprocessor,
            },
        ),
        "script" => {
            let target = text("path");
            let hash = value["hash"].as_str().filter(|h| !h.is_empty());
            // A draft of the script runs even where the step pins a hash.
            let (content, language, schema) = match hash {
                Some(hash) if get_draft(ctx, "script", &target).await?.is_none() => {
                    let deployed = ctx
                        .get(&ctx.ws(&format!("scripts/get/h/{}", enc(hash))))
                        .await?;
                    (
                        deployed["content"].as_str().unwrap_or_default().to_string(),
                        deployed["language"]
                            .as_str()
                            .unwrap_or_default()
                            .to_string(),
                        deployed.get("schema").filter(|s| !s.is_null()).cloned(),
                    )
                }
                _ => {
                    let loaded = load_script_to_run(ctx, &target).await?;
                    (loaded.content, loaded.language, loaded.schema)
                }
            };
            step(
                "script",
                format!("Starting test run of script step \"{step_id}\"..."),
                schema,
                Some(content.clone()),
                Some(language.clone()),
                RunTarget::ScriptPreview { path: Some(target), language, content, preprocessor },
            )
        }
        "flow" => {
            // Only a draft is previewed; a deployed subflow runs by path, as its parent
            // flow would run it.
            let target = text("path");
            let subflow = load_flow(ctx, &target).await?;
            let schema = subflow.flow.get("schema").filter(|s| !s.is_null()).cloned();
            if subflow.is_draft {
                step(
                    "flow",
                    format!("Starting test run of draft flow step \"{step_id}\"..."),
                    schema,
                    None,
                    None,
                    RunTarget::FlowPreview {
                        path: target,
                        value: flow_preview_value(&subflow.flow),
                        memory_id: None,
                        fresh_conversation: false,
                    },
                )
            } else {
                step(
                    "flow",
                    format!("Starting test run of flow step \"{step_id}\"..."),
                    schema,
                    None,
                    None,
                    RunTarget::FlowByPath { path: target, chat_enabled: false },
                )
            }
        }
        "aiagent" | "aidecision" => step(
            "flow",
            if module_type == "aiagent" {
                format!("Starting test run of agent step \"{step_id}\"...")
            } else {
                format!("Starting test run of AI decision step \"{step_id}\"...")
            },
            None,
            None,
            None,
            RunTarget::Step {
                flow_path: path.to_string(),
                step: json!({ "id": module["id"], "value": value }),
            },
        ),
        other => {
            let mut patch = Map::new();
            patch.insert(
                "content".into(),
                json!(format!("Step type \"{other}\" not supported for testing")),
            );
            patch.insert(
                "error".into(),
                json!(format!("Cannot test step of type \"{other}\"")),
            );
            ctx.effect(Effect::Status(patch));
            return Err(format!(
                "Cannot test step of type \"{other}\". Supported types: rawscript, script, flow, aiagent, aidecision"
            ));
        }
    })
}

async fn test_run_step(ctx: &Ctx<'_>, args: &Value) -> ToolResult {
    let path = str_arg(args, "path")?;
    let step_id = str_arg(args, "stepId")?;
    run_tool(
        ctx,
        args,
        resolve_step(ctx, path, step_id),
        async |mut resolved: Resolved| {
            let module = resolved.module.clone().unwrap_or_default();
            let value = &module["value"];
            // A preprocessor takes the arguments of its own entrypoint, which no schema declares.
            let entrypoint = (module["id"] == "preprocessor").then_some("preprocessor");
            let mut proposed = proposed_args(args);
            match value["type"].as_str().unwrap_or_default() {
                "rawscript" | "script" => {
                    let (code, lang) = (resolved.code.clone(), resolved.lang.clone());
                    resolved.schema = schema_for_test_run(
                        ctx.w_id,
                        &lang.unwrap_or_default(),
                        &code.unwrap_or_default(),
                        resolved.schema.filter(|_| value["type"] == "script"),
                        entrypoint,
                    );
                }
                "aiagent" => {
                    let (keys, form_args) =
                        agent_step_form(&migrated_agent_value(value), &proposed);
                    let properties: Map<String, Value> =
                        keys.into_iter().map(|key| (key, json!({}))).collect();
                    resolved.schema = Some(json!({ "properties": properties }));
                    proposed = form_args;
                }
                // What a run supplies is the state; the provider and questions are the step's own.
                "aidecision" => resolved.schema = Some(json!({ "properties": { "state": {} } })),
                // The subflow's own schema, which a deployed one may lack: then nothing conforms.
                _ => {}
            }
            let label = format!("step {step_id}");
            run_resolved_with(ctx, args, path, resolved, proposed, "step", &label, "test").await
        },
    )
    .await
}

fn migrated_agent_value(value: &Value) -> Value {
    let mut value = value.clone();
    if let Some(transforms) = value
        .get_mut("input_transforms")
        .and_then(Value::as_object_mut)
    {
        migrate_agent_transforms(transforms);
    }
    value
}

// ============================================================================
// Reading runs back
// ============================================================================

/// Compact metadata for one run: what identifies it and how it ended.
fn summarize_run(job: &Value) -> Map<String, Value> {
    let mut out = Map::new();
    for (key, source) in [
        ("id", "id"),
        ("job_kind", "job_kind"),
        ("path", "script_path"),
        ("created_by", "created_by"),
        ("created_at", "created_at"),
        ("started_at", "started_at"),
        ("schedule_path", "schedule_path"),
        ("is_flow_step", "is_flow_step"),
        ("tag", "tag"),
        ("worker", "worker"),
    ] {
        if let Some(value) = job.get(source) {
            out.insert(key.into(), value.clone());
        }
    }
    let flag = |key: &str| truthy(job.get(key));
    let status = if job.get("success").is_some() {
        // `success` is true for a skipped job too, so it is read last.
        if flag("canceled") {
            "canceled"
        } else if flag("is_skipped") {
            "skipped"
        } else if flag("success") {
            "success"
        } else {
            "failure"
        }
    } else if !flag("running") {
        "queued"
    } else if flag("suspend") {
        // Parked on an approval or a parallelism slot, not working.
        "suspended"
    } else {
        "running"
    };
    out.insert("status".into(), status.into());
    if job.get("success").is_some() {
        if let Some(duration) = job.get("duration_ms") {
            out.insert("duration_ms".into(), duration.clone());
        }
    }
    out
}

async fn list_runs(ctx: &Ctx<'_>, args: &Value) -> ToolResult {
    let limit = args
        .get("limit")
        .and_then(Value::as_u64)
        .unwrap_or(30)
        .clamp(1, 100);
    let mut query = format!("per_page={limit}");
    for (param, arg) in [
        ("script_path_exact", "path"),
        ("created_by", "created_by"),
        ("label", "label"),
    ] {
        if let Some(value) = opt_str_arg(args, arg) {
            query.push_str(&format!("&{param}={}", enc(value)));
        }
    }
    for flag in ["success", "running"] {
        if let Some(value) = args.get(flag).and_then(Value::as_bool) {
            query.push_str(&format!("&{flag}={value}"));
        }
    }
    let jobs = ctx.get(&ctx.ws(&format!("jobs/list?{query}"))).await?;
    let runs: Vec<Value> = jobs
        .as_array()
        .into_iter()
        .flatten()
        .map(|job| Value::Object(summarize_run(job)))
        .collect();
    Ok(pretty(&Value::Array(runs)))
}

async fn cancel_job(ctx: &Ctx<'_>, args: &Value) -> ToolResult {
    let id = str_arg(args, "id")?;
    Ok(
        match ctx
            .post(
                &ctx.ws(&format!("jobs_u/queue/cancel/{}", enc(id))),
                json!({}),
            )
            .await
        {
            Ok(_) => format!("Job {id} was canceled."),
            Err(e) => format!(
                "Failed to cancel job {id}: {}. It may have already finished.",
                api_message(&e)
            ),
        },
    )
}

async fn list_pending_approvals(ctx: &Ctx<'_>, args: &Value) -> ToolResult {
    let listed = ctx.get(&ctx.ws("jobs/approvals/waiting?all=true")).await?;
    let path = opt_str_arg(args, "path");
    let approvals: Vec<Value> = listed["approvals"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|a| path.is_none_or(|p| a["flow_path"].as_str() == Some(p)))
        .cloned()
        .collect();
    let total = listed["total"].as_u64().unwrap_or(approvals.len() as u64);
    let mut out = json!({ "approvals": approvals });
    // The server returns the most recent of what it lists; a path filter applies to those only.
    if total > listed["approvals"].as_array().map_or(0, |a| a.len() as u64) {
        out["note"] = format!(
            "Only the {} most recent of {total} waiting approvals were read.",
            listed["approvals"].as_array().map_or(0, Vec::len)
        )
        .into();
    }
    Ok(pretty(&out))
}

/// An approval step's form as the approval page reads it: a flow step's `resume_form` nests the
/// schema under `schema`, and a workflow as code may give the field map alone, with no
/// `properties`, which would otherwise read as a step without a form.
fn approval_form(form_schema: &Value) -> Value {
    let raw = form_schema.get("schema").unwrap_or(form_schema);
    match raw.as_object() {
        Some(fields) if !fields.is_empty() && !fields.contains_key("properties") => json!({
            "properties": raw,
            "order": fields.keys().collect::<Vec<_>>(),
        }),
        _ => raw.clone(),
    }
}

async fn approve_run(ctx: &Ctx<'_>, args: &Value) -> ToolResult {
    let id = str_arg(args, "id")?;
    let approved = args
        .get("approved")
        .and_then(Value::as_bool)
        .unwrap_or(true);
    let given_payload = match args.get("payload") {
        None | Some(Value::Null) => None,
        Some(Value::Object(m)) => Some(m.clone()),
        Some(_) => return Err("`payload` must be an object".to_string()),
    };
    let info = ctx
        .get(&ctx.ws(&format!("jobs_u/flow/approval_info/{}", enc(id))))
        .await
        .map_err(|e| {
            format!(
                "Could not read the approval of run {id}: {}",
                api_message(&e)
            )
        })?;
    if info["can_approve"].as_bool() == Some(false) {
        return Err(format!(
            "You cannot approve or deny run {id}: its approval step limits who may answer it."
        ));
    }
    let form = &approval_form(&info["form_schema"]);
    let has_form = form["properties"]
        .as_object()
        .is_some_and(|p| !p.is_empty());
    // What the approval page shows the user: the form prefilled with the step's defaults,
    // its fields' options, and the step's description.
    let form_text = || {
        let mut out = json!({ "schema": form });
        for key in ["default_args", "enums", "description"] {
            if !info[key].is_null() {
                out[key] = info[key].clone();
            }
        }
        out.to_string()
    };
    let mut payload = Map::new();
    if approved {
        // The form is the flow's next steps' inputs: the model is shown it before approving,
        // as the user would be, rather than approving past it with empty values.
        if has_form && given_payload.is_none() {
            return Err(format!(
                "Run {id} was not approved: its approval step has a form. Fill it with the user and pass its values in `payload` (`{{}}` keeps the defaults). The form: {}",
                form_text()
            ));
        }
        // As the approval page submits it: the step's defaults, under the values given.
        if let Some(defaults) = info["default_args"].as_object() {
            payload.extend(defaults.clone());
        }
    }
    payload.extend(given_payload.unwrap_or_default());
    if let Some(reason) = opt_str_arg(args, "reason").filter(|r| !r.trim().is_empty()) {
        payload.insert("reason".into(), reason.into());
    }
    if approved {
        let missing: Vec<&str> = form["required"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .filter(|k| payload.get(*k).is_none_or(Value::is_null))
            .collect();
        if !missing.is_empty() {
            return Err(format!(
                "Run {id} was not approved: its approval form requires {}. Ask the user for them and pass them in `payload`. The form: {}",
                missing.join(", "),
                form_text()
            ));
        }
    }
    let body = json!({ "approved": approved, "payload": Value::Object(payload) });
    ctx.post(
        &ctx.ws(&format!("jobs_u/flow/resume_suspended/{}", enc(id))),
        body,
    )
    .await
    .map_err(|e| {
        let verb = if approved { "approve" } else { "deny" };
        if e.starts_with("404") {
            format!("Failed to {verb} run {id}: it is not waiting on an approval (it may have finished, been canceled or been answered already).")
        } else {
            format!("Failed to {verb} run {id}: {}", api_message(&e))
        }
    })?;
    let given = info["approvers"].as_array().map_or(0, Vec::len) as u64 + 1;
    Ok(match info["required_events"].as_u64() {
        _ if !approved => format!("Run {id} was denied: its flow stops at the approval step."),
        Some(required) if given < required => format!(
            "Your approval of run {id} was recorded ({given} of {required} required); the run stays suspended until the rest approve."
        ),
        Some(_) => format!("Run {id} was approved and resumes."),
        // A workflow as code does not say how many approvals its step needs.
        None => format!(
            "Your approval of run {id} was recorded; the run resumes once it has every approval it needs."
        ),
    })
}

/// Per-entry result budget asked of the server for the tree view.
const TREE_RESULT_HEAD_CHARS: usize = 700;
/// Cap on a full payload handed to the model: a drilled step result, and the run's own
/// args, result and logs.
const STEP_RESULT_MAX_CHARS: usize = 12000;
/// Cap on the whole rendered tree; heads shrink progressively to fit.
const TREE_TOTAL_BUDGET_CHARS: usize = 20000;
const MAX_FAILED_ITERATIONS_SHOWN: usize = 3;
/// `(head, success_head)` tried in order until the tree fits: succeeded steps lose
/// their results first so failure detail survives longest.
const SHRINK_LADDER: [(usize, usize); 4] = [
    (TREE_RESULT_HEAD_CHARS, TREE_RESULT_HEAD_CHARS),
    (250, 250),
    (250, 0),
    (100, 0),
];
/// Module types whose sibling jobs are iterations or branches; sibling jobs of any
/// other step are retry attempts of it.
const FAN_OUT_MODULE_TYPES: [&str; 6] = [
    "forloopflow",
    "whileloopflow",
    "branchall",
    "branchone",
    "trycatch",
    "aiagent",
];
const LOGS_UNREADABLE: &str = "Logs could not be read for this run.";

/// A run's jobs as the server lists them, depth-first, with each one's children.
struct RunTree<'a> {
    entries: &'a [Value],
    children: Vec<Vec<usize>>,
    /// The card lists a top-level loop's latest iterations, up to this many, where the model
    /// reads its failed ones and its last. Nested loops keep the model's: at every depth the
    /// listing would multiply.
    card_iterations: Option<usize>,
}

impl<'a> RunTree<'a> {
    fn new(entries: &'a [Value]) -> Self {
        let depth = |i: usize| entries[i]["depth"].as_i64().unwrap_or(0);
        let mut children = vec![Vec::new(); entries.len()];
        let mut stack: Vec<usize> = Vec::new();
        for i in 0..entries.len() {
            while stack.last().is_some_and(|&top| depth(top) >= depth(i)) {
                stack.pop();
            }
            if let Some(&parent) = stack.last() {
                children[parent].push(i);
            }
            stack.push(i);
        }
        RunTree { entries, children, card_iterations: None }
    }

    fn status(&self, i: usize) -> &str {
        self.entries[i]["status"].as_str().unwrap_or_default()
    }

    fn shape_step(
        &self,
        i: usize,
        heads: (usize, usize),
        iteration: Option<&Value>,
    ) -> Map<String, Value> {
        let entry = &self.entries[i];
        let mut out = Map::new();
        if let Some(step) = entry["step_path"].as_str().filter(|s| !s.is_empty()) {
            out.insert("step".into(), step.into());
        }
        if let Some(iteration) = iteration {
            out.insert("iteration".into(), iteration.clone());
        }
        for key in ["label", "job_id", "status"] {
            if let Some(value) = entry.get(key) {
                out.insert(key.into(), value.clone());
            }
        }
        if let Some(duration) = entry.get("duration_ms").filter(|d| !d.is_null()) {
            out.insert("duration_ms".into(), duration.clone());
        }
        if let Some(prefix) = entry["result_prefix"].as_str() {
            let budget = if truthy(entry.get("success")) {
                heads.1
            } else {
                heads.0
            };
            let length = entry["result_length"].as_u64();
            if budget == 0 {
                if let Some(length) = length {
                    out.insert("result_total_chars".into(), length.into());
                }
            } else {
                // The server counts code points, so sizes are compared in them.
                let head = js_head(prefix, budget);
                let total = length.unwrap_or(prefix.chars().count() as u64);
                out.insert("result".into(), head.into());
                if total > head.chars().count() as u64 {
                    out.insert("result_total_chars".into(), total.into());
                }
            }
        }
        let steps = self.shape_children(i, heads);
        if !steps.is_empty() {
            out.insert("steps".into(), steps.into());
        }
        out
    }

    /// Sibling jobs grouped by flow step, so the iterations, branches or attempts of
    /// one step read as one entry.
    fn shape_children(&self, i: usize, heads: (usize, usize)) -> Vec<Value> {
        let mut groups: Vec<(String, Vec<usize>)> = Vec::new();
        for &child in &self.children[i] {
            let entry = &self.entries[child];
            let step_id = match entry["flow_step_id"].as_str() {
                Some(id) => id.to_string(),
                None => format!("job:{}", entry["job_id"].as_str().unwrap_or_default()),
            };
            match groups.iter_mut().find(|(id, _)| *id == step_id) {
                Some((_, nodes)) => nodes.push(child),
                None => groups.push((step_id, vec![child])),
            }
        }
        groups
            .iter()
            .map(|(step_id, nodes)| Value::Object(self.shape_group(step_id, nodes, heads)))
            .collect()
    }

    fn shape_group(
        &self,
        step_id: &str,
        nodes: &[usize],
        heads: (usize, usize),
    ) -> Map<String, Value> {
        let first = &self.entries[nodes[0]];
        if nodes.len() == 1 && first["sibling_count"].as_i64().is_some_and(|n| n <= 1) {
            return self.shape_step(nodes[0], heads, None);
        }
        let step = first["step_path"].as_str().unwrap_or(step_id);
        let parent_type = first["parent_module_type"].as_str().unwrap_or_default();
        let mut out = Map::new();
        out.insert("step".into(), step.into());
        if parent_type == "branchall" {
            out.insert("type".into(), "branchall".into());
            let branches: Vec<Value> = nodes
                .iter()
                .map(|&n| Value::Object(self.shape_step(n, heads, None)))
                .collect();
            out.insert("branches".into(), branches.into());
            return out;
        }

        let index = |n: usize| &self.entries[n]["sibling_index"];
        let mut by_index = nodes.to_vec();
        by_index.sort_by_key(|&n| index(n).as_i64().unwrap_or(0));
        let last = by_index[by_index.len() - 1];

        if !parent_type.is_empty() && !FAN_OUT_MODULE_TYPES.contains(&parent_type) {
            // A retried step: the last attempt is its outcome, earlier ones are
            // status-only references.
            let mut shaped = self.shape_step(last, heads, None);
            shaped.insert("attempts".into(), by_index.len().into());
            let previous: Vec<Value> = by_index[..by_index.len() - 1]
                .iter()
                .map(|&n| {
                    json!({
                        "attempt": index(n),
                        "status": self.status(n),
                        "job_id": self.entries[n]["job_id"],
                    })
                })
                .collect();
            shaped.insert("previous_attempts".into(), previous.into());
            return shaped;
        }

        let count = |status: &str| {
            by_index
                .iter()
                .filter(|&&n| self.status(n) == status)
                .count()
        };
        let ok = count("success");
        let failed: Vec<usize> = by_index
            .iter()
            .copied()
            .filter(|&n| matches!(self.status(n), "failure" | "canceled"))
            .collect();
        let skipped = count("skipped");
        // Skipped is terminal: only running, queued and suspended are unfinished.
        let unfinished = by_index.len() - ok - failed.len() - skipped;
        let top_level = first["depth"].as_i64().is_some_and(|d| d <= 1);
        let latest = self.card_iterations.filter(|_| top_level);
        let shown: Vec<usize> = match latest {
            Some(limit) => by_index[by_index.len().saturating_sub(limit)..].to_vec(),
            None => {
                let mut shown: Vec<usize> = failed
                    .iter()
                    .copied()
                    .take(MAX_FAILED_ITERATIONS_SHOWN)
                    .collect();
                if !shown.contains(&last) {
                    shown.push(last);
                }
                shown
            }
        };

        out.insert(
            "type".into(),
            if parent_type.is_empty() {
                "loop"
            } else {
                parent_type
            }
            .into(),
        );
        out.insert("iterations".into(), by_index.len().into());
        out.insert("ok".into(), ok.into());
        if !failed.is_empty() {
            let indices: Vec<Value> = failed.iter().map(|&n| index(n).clone()).collect();
            out.insert("failed_iterations".into(), indices.into());
        }
        if skipped > 0 {
            out.insert("skipped".into(), skipped.into());
        }
        if unfinished > 0 {
            out.insert("unfinished".into(), unfinished.into());
        }
        let iterations: Vec<Value> = shown
            .iter()
            .map(|&n| Value::Object(self.shape_step(n, heads, Some(index(n)))))
            .collect();
        out.insert("iterations_shown".into(), iterations.into());
        if by_index.len() > shown.len() {
            out.insert(
                "iterations_elided".into(),
                (by_index.len() - shown.len()).into(),
            );
        }
        if latest.is_some() {
            // The ones left out all came before the ones listed.
            out.insert("iterations_latest".into(), true.into());
        }
        out
    }

    fn render(
        &self,
        note: Option<&str>,
        heads: (usize, usize),
        run_overrides: &Map<String, Value>,
    ) -> Value {
        let mut run = self.shape_step(0, heads, None);
        let steps = run.shift_remove("steps");
        let kind = self.entries[0]["kind"].as_str().unwrap_or_default();
        // The server labels every depth-0 job "Flow", a plain script run included.
        if steps.is_none() && kind != "flow" && kind != "flowpreview" {
            run.insert("label".into(), format!("Job ({kind})").into());
        }
        // A replacement result supersedes the tree entry's head. Without one the head
        // stays: it is a real prefix of a payload too big to be read whole.
        if run_overrides.contains_key("result") {
            run.shift_remove("result");
            run.shift_remove("result_total_chars");
        }
        for (key, value) in run_overrides {
            run.insert(key.clone(), value.clone());
        }
        let mut out = Map::new();
        if let Some(note) = note {
            out.insert("note".into(), note.into());
        }
        out.insert("run".into(), Value::Object(run));
        if let Some(steps) = steps {
            out.insert("steps".into(), steps);
            out.insert(
                "hint".into(),
                format!("Step results are truncated. Call get_run again with step=\"<step>\" (e.g. \"b/c\", or \"b[12]\" for one loop iteration) for a step's result in full (up to {STEP_RESULT_MAX_CHARS} chars), or with id set to a step's job_id for that step's own args, result and logs.").into(),
            );
        }
        Value::Object(out)
    }
}

/// Render a run's execution tree around the run's own summary and payloads
/// (`run_overrides`), shrinking result heads until the tree fits its budget.
fn shape_flow_run_tree(response: &Value, run_overrides: &Map<String, Value>) -> String {
    let entries = response["entries"]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or_default();
    if entries.is_empty() {
        return pretty1(&json!({ "run": run_overrides }));
    }
    let mut notes = Vec::new();
    if let Some(enclosing) = response["enclosing_job"].as_str().filter(|j| !j.is_empty()) {
        notes.push(format!("This job is a step of a larger flow run — its enclosing run is {enclosing}; pass that id to see more of the tree."));
    }
    if truthy(response.get("truncated")) {
        notes.push(format!("The run has more jobs than the server returns — this tree only covers the first {} (depth-first), so tallies may undercount.", entries.len()));
    }
    if truthy(response.get("scope_filtered")) {
        notes.push(
            "Your token is tag-scoped: steps running on other tags are omitted from this tree."
                .to_string(),
        );
    }
    let note = (!notes.is_empty()).then(|| notes.join(" "));

    // The budget caps the tree, not the run's own args, result and logs: those are
    // capped on their own.
    let override_chars = js_len(&pretty1(&Value::Object(run_overrides.clone())));
    let tree = RunTree::new(entries);
    let mut rendered = String::new();
    for heads in SHRINK_LADDER {
        rendered = pretty1(&tree.render(note.as_deref(), heads, run_overrides));
        if js_len(&rendered).saturating_sub(override_chars) <= TREE_TOTAL_BUDGET_CHARS {
            return rendered;
        }
    }
    format!(
        "{}\n… (tree truncated at {TREE_TOTAL_BUDGET_CHARS} chars — drill into specific steps with the step parameter)",
        js_head(&rendered, TREE_TOTAL_BUDGET_CHARS + override_chars)
    )
}

/// Cap a payload to `STEP_RESULT_MAX_CHARS`. `tail` keeps the end, for logs, where the
/// failure is at the bottom.
fn cap(text: &str, tail: bool) -> String {
    if js_len(text) <= STEP_RESULT_MAX_CHARS {
        return text.to_string();
    }
    let total = text.chars().count();
    if total <= STEP_RESULT_MAX_CHARS {
        return text.to_string();
    }
    let note = format!("… (truncated: {total} chars total)");
    if tail {
        format!("{note}\n{}", js_tail(text, STEP_RESULT_MAX_CHARS))
    } else {
        format!("{}\n{note}", js_head(text, STEP_RESULT_MAX_CHARS))
    }
}

fn stringify(value: &Value) -> String {
    match value {
        Value::String(text) => text.clone(),
        other => pretty1(other),
    }
}

async fn get_run(ctx: &Ctx<'_>, args: &Value) -> ToolResult {
    read_run(ctx, args, false).await
}

/// `get_run`'s answer, and with `card` what the run card draws of it, which costs more reads
/// than the model's answer: only `show_run`, the card's own refresh, asks for it.
async fn read_run(ctx: &Ctx<'_>, args: &Value, card: bool) -> ToolResult {
    let id = str_arg(args, "id")?;
    let results_route = |max: usize| {
        ctx.ws(&format!(
            "jobs_u/get_flow_all_results/{}?max_result_len={max}",
            enc(id)
        ))
    };
    if let Some(step) = opt_str_arg(args, "step").filter(|s| !s.is_empty()) {
        let route = format!(
            "{}&step={}",
            results_route(STEP_RESULT_MAX_CHARS),
            enc(step)
        );
        let response = ctx.get(&route).await?;
        let finished = finished_step_job(&response);
        if let Some(job_id) = finished {
            ctx.effect(Effect::InspectedRun { job_id: job_id.to_string() });
        }
        let images = match finished.filter(|_| ctx.reads_images() && !card) {
            Some(job_id) => step_images(ctx, job_id, &response["entries"][0]).await,
            None => None,
        };
        return Ok(step_result(&response, step, images.as_ref()));
    }

    // Only the job read is load-bearing: logs and the step tree each answer part of
    // the question, so neither failing costs the rest.
    let job_route = ctx.ws(&format!("jobs_u/get/{}?no_logs=true&no_code=true", enc(id)));
    let logs_route = ctx.ws(&format!(
        "jobs_u/get_logs/{}?remove_ansi_warnings=true",
        enc(id)
    ));
    let tree_route = results_route(TREE_RESULT_HEAD_CHARS);
    // The card reads only the end of the log, below; the model's answer, the whole of it.
    let logs = async {
        match card {
            true => Err(String::new()),
            false => ctx.request("GET", &logs_route, None).await,
        }
    };
    let (job, logs, results) = tokio::join!(ctx.get(&job_route), logs, ctx.get(&tree_route));
    let results = results.unwrap_or_else(|_| json!({ "entries": [] }));
    if let (true, Ok(job)) = (card, &job) {
        let mut details = Map::new();
        let entries = results["entries"]
            .as_array()
            .map(Vec::as_slice)
            .unwrap_or_default();
        let mut steps = card_steps(entries, job);
        details.extend(agent_card(job, &mut steps));
        details.insert("step_list".into(), steps.into());
        let mut logs = log_tail(ctx, id, CARD_LOG_CHARS).await;
        // `getupdate` reads only what is still in the database, and archiving can leave
        // little there. A finished run is not refreshed again, so it can afford the full read.
        let short = |(tail, cut): &(String, bool)| *cut && js_len(tail) < CARD_LOG_CHARS as usize;
        if job.get("success").is_some() && logs.as_ref().is_some_and(short) {
            if let Ok(full) = ctx.request("GET", &logs_route, None).await {
                let tail = js_tail(&full, CARD_LOG_CHARS as usize);
                logs = Some((tail.to_string(), tail.len() < full.len()));
            }
        }
        if let Some((tail, cut)) = logs.as_ref().filter(|(tail, _)| !tail.trim().is_empty()) {
            if *cut {
                details.insert("logs_cut".into(), true.into());
            }
            details.insert("logs".into(), tail.clone().into());
        }
        // While a run goes on, its latest log line says what it is doing: a flow's is in the
        // deepest step still running, a script's in its own log.
        if job.get("success").is_none() {
            let running = entries
                .iter()
                .skip(1)
                .filter(|e| e["status"] == "running")
                .filter_map(|e| e["job_id"].as_str())
                .last();
            let live = match running {
                Some(step) => log_tail(ctx, step, 400).await,
                None => logs,
            };
            if let Some((tail, tail_cut)) = &live {
                let lines: Vec<&str> = tail.lines().collect();
                let last = lines.iter().rposition(|l| !l.trim().is_empty());
                if let Some((i, line)) = last.map(|i| (i, lines[i])) {
                    // The tail's first line starts where the read did, often mid-line.
                    let lead = if *tail_cut && i == 0 { "…" } else { "" };
                    let line = line.trim();
                    let head = js_head(line, 300);
                    if head.len() < line.len() {
                        details.insert("live_log_cut".into(), true.into());
                    }
                    details.insert("live_log".into(), format!("{lead}{head}").into());
                }
            }
        }
        let (mut whole, slot) = big_image_result(ctx, id, job, entries.first())
            .await
            .unzip();
        if whole.is_none() {
            whole = big_file_result(ctx, id, job, entries.first()).await;
        }
        if let Some(result) = whole.as_ref().or(job.get("result")) {
            if let Some(image) = read_card_image(ctx, result, slot.flatten()).await {
                details.insert("image".into(), image);
            }
            let files = result_files(result);
            if files.iter().any(ResultFile::downloadable) {
                details.insert("download".into(), true.into());
            }
            if result.is_array() && !files.is_empty() {
                details.insert("files".into(), card_files(ctx, &files).await.into());
                details.insert("files_total".into(), files.len().into());
            }
        }
        match whole {
            Some(whole) => {
                let mut job = job.clone();
                job["result"] = whole;
                report_run(ctx, id, Some(&job), details);
            }
            None => report_run(ctx, id, Some(job), details),
        }
    }
    let job = job?;
    let images = match ctx.reads_images() && !card {
        true => attach_result_images(ctx, id, job.get("result"), results["entries"].get(0)).await,
        false => None,
    };
    let run = shape_run(id, &job, logs, &results, images.as_ref());
    ctx.effect(Effect::InspectedRun { job_id: id.to_string() });
    Ok(match ctx.link(&format!("/run/{}", enc(id))) {
        Some(url) => format!("{run}\n\nRun page: {url}"),
        None => run,
    })
}

/// The kind of image a result the job read swapped for a marker looks like (`png`, `jpeg`,
/// `gif` or `svg`), from the head of it the step tree carries, and the result's length in
/// characters.
fn too_big_image<'a>(result: Option<&Value>, root: Option<&'a Value>) -> Option<(&'a str, u64)> {
    if result? != TOO_BIG {
        return None;
    }
    let root = root?;
    let kind = root["result_prefix"]
        .as_str()?
        .strip_prefix("{\"")?
        .split('"')
        .next()?;
    ["png", "jpeg", "gif", "svg"]
        .contains(&kind)
        .then_some((kind, root["result_length"].as_u64()?))
}

/// The job read swaps a result past ~90 KB for a marker, so the card reads an image again
/// by its one field. The step tree's head of the result says which it is.
async fn big_image_result(
    ctx: &Ctx<'_>,
    id: &str,
    job: &Value,
    root: Option<&Value>,
) -> Option<(Value, Option<ReadSlot>)> {
    let (kind, length) = too_big_image(job.get("result"), root)?;
    // An SVG is drawn from its markup, never from a copy.
    let max = if kind == "svg" {
        CARD_IMAGE_CHARS
    } else {
        MAX_SOURCE_CHARS
    };
    read_whole_image(ctx, id, kind, length, max)
        .await
        .ok()
        .flatten()
}

/// A PDF or file result the job read swapped for a marker, as the card names it and offers
/// it to download: its shape, from its keys and its `filename` read on its own, with the
/// payload left out. `load_file` reads the bytes when the user downloads it.
async fn big_file_result(
    ctx: &Ctx<'_>,
    id: &str,
    job: &Value,
    root: Option<&Value>,
) -> Option<Value> {
    if job.get("result")? != TOO_BIG {
        return None;
    }
    let root = root?;
    let prefix = root["result_prefix"].as_str()?;
    let readable = root["result_length"].as_u64()? <= MAX_FILE_RESULT_CHARS as u64;
    if !readable
        || !["{\"pdf\": ", "{\"file\": "]
            .iter()
            .any(|p| prefix.starts_with(p))
    {
        return None;
    }
    let route = ctx.ws(&format!("jobs_u/completed/get_result_shape/{}", enc(id)));
    let shape = ctx.get(&route).await.ok()?;
    let keys: Vec<&str> = shape["keys"]
        .as_array()?
        .iter()
        .filter_map(Value::as_str)
        .collect();
    // The card names `{file, filename}` by its filename; `load_file` reads the name of any
    // file from the result itself.
    let name = match keys[..] {
        ["file", "filename"] => {
            let route = ctx.ws(&format!(
                "jobs/completed/get_result/{}?json_path=filename",
                enc(id)
            ));
            ctx.get(&route)
                .await
                .ok()
                .and_then(|n| n.as_str().map(str::to_string))
        }
        _ => None,
    };
    file_stand_in(&keys, prefix.starts_with("{\"file\": {"), name.as_deref())
}

/// The shape `big_file_result` hands the card for a file result with these top-level `keys`,
/// `nested` when its `file` is an object: a payload that reads as base64 where the result's
/// is, so the card names it and offers to download it as it does a small one.
fn file_stand_in(keys: &[&str], nested: bool, name: Option<&str>) -> Option<Value> {
    const LEFT_OUT: &str = "AA==";
    Some(match (keys, nested, name) {
        (["pdf"], false, _) => json!({ "pdf": LEFT_OUT }),
        (["file"], false, _) => json!({ "file": LEFT_OUT }),
        (["file"], true, _) => json!({ "file": { "content": LEFT_OUT } }),
        (["file", "filename"], false, Some(name)) => json!({ "file": LEFT_OUT, "filename": name }),
        _ => return None,
    })
}

/// The image the card draws for a result `card_image` leaves out: an inline image past the
/// card's size, from a JPEG copy, and a file in object storage, read as the caller. `slot` is
/// the one an inline image's read took. A copy names the file it stands for, which the card
/// tells the user it is not showing.
async fn read_card_image(ctx: &Ctx<'_>, result: &Value, slot: Option<ReadSlot>) -> Option<Value> {
    let read = match image_refs(result).as_slice() {
        [ImageRef::Inline { data, .. }] if data.len() > CARD_IMAGE_CHARS => {
            decode_inline_image(data, slot, CARD_FIT).await
        }
        // A list of files is named and linked: the card draws one image.
        [ImageRef::S3 { key, storage }] if !result.is_array() => {
            read_s3_image(ctx, key, *storage, CARD_FIT).await
        }
        _ => return None,
    };
    let Attachment { image, copy } = read.ok()?;
    let kind = image.mime_type.strip_prefix("image/")?;
    let mut drawn = json!({ "type": kind, "data": image.data });
    if let Some(copy) = copy {
        drawn["original"] = json!({
            "width": copy.of_width,
            "height": copy.of_height,
            "bytes": copy.of_bytes,
            "type": copy.of_mime_type.strip_prefix("image/"),
        });
    }
    Some(drawn)
}

/// A file a run's result is, which the card's Download button hands the user.
#[derive(Debug, PartialEq)]
enum ResultFile<'a> {
    /// `disabled` by the file's `disable_download`, which hides the run page's download too.
    S3 { key: &'a str, storage: Option<&'a str>, disabled: bool },
    /// An image, PDF or other file as base64, or an SVG's markup, under the kind its key
    /// names, and the name a `file` gives itself.
    Inline { kind: &'a str, data: &'a str, name: Option<&'a str> },
}

impl ResultFile<'_> {
    /// Object storage is read through Enterprise Edition's routes only.
    fn downloadable(&self) -> bool {
        match self {
            ResultFile::S3 { disabled, .. } => {
                !disabled && cfg!(all(feature = "private", feature = "parquet"))
            }
            ResultFile::Inline { .. } => true,
        }
    }
}

/// The files a result is, in the shapes the run page offers to download: a file in object
/// storage or a list of them, whatever their extension, or a PNG, JPEG, GIF, PDF, SVG or
/// named file inline.
fn result_files(result: &Value) -> Vec<ResultFile<'_>> {
    if let Some(items) = result.as_array() {
        let files = items.iter().map(s3_object).collect::<Option<Vec<_>>>();
        return files.filter(|_| items.len() <= 100).unwrap_or_default();
    }
    s3_object(result)
        .or_else(|| inline_file(result))
        .into_iter()
        .collect()
}

fn s3_object(file: &Value) -> Option<ResultFile<'_>> {
    let (key, storage) = s3_file(file).filter(|_| file.is_object())?;
    let disabled = file.get("disable_download").and_then(Value::as_bool) == Some(true);
    Some(ResultFile::S3 { key, storage, disabled })
}

fn inline_file(result: &Value) -> Option<ResultFile<'_>> {
    let named = result.get("filename").and_then(Value::as_str);
    let (kind, data, name) = match (result.get("file").and_then(Value::as_str), named) {
        (Some(data), Some(name)) => ("file", data, Some(name)),
        _ => {
            let (kind, data) = single_file(result)?;
            let name = result.pointer("/file/filename").and_then(Value::as_str);
            (kind, data, name)
        }
    };
    let inline = match kind {
        "png" | "jpeg" | "gif" | "pdf" | "file" => is_base64(data),
        "svg" => true,
        _ => false,
    };
    inline.then_some(ResultFile::Inline { kind, data, name })
}

fn file_name(key: &str) -> &str {
    key.rsplit('/')
        .next()
        .filter(|n| !n.is_empty())
        .unwrap_or(key)
}

/// The tiles of a list's card, each image drawn from a copy of at most 640 px on a side and
/// 180 KB, so that together they stay within one image's `CARD_IMAGE_CHARS`. A longer list
/// tiles one file fewer: its last tile counts the files left out.
const CARD_FILES: usize = 4;
const THUMB_FIT: Fit = Fit { max_bytes: 180_000, copy_side: 640 };

/// The first files of a list result as the card tiles them: each named, and an image drawn
/// from a small copy. Read one at a time, as `get_run` reads a list. A read that waited its
/// 5 s for a slot ends the reads, so a card waits that long once, not once per tile.
async fn card_files(ctx: &Ctx<'_>, files: &[ResultFile<'_>]) -> Vec<Value> {
    let mut tiles = Vec::new();
    let mut busy = false;
    let shown = if files.len() > CARD_FILES {
        CARD_FILES - 1
    } else {
        CARD_FILES
    };
    for file in files.iter().take(shown) {
        let ResultFile::S3 { key, storage, .. } = *file else {
            continue;
        };
        let mut tile = json!({ "name": file_name(key), "download": file.downloadable() });
        if has_image_extension(key) && !busy {
            match read_s3_image(ctx, key, storage, THUMB_FIT).await {
                Ok(read) => {
                    if let Some(kind) = read.image.mime_type.strip_prefix("image/") {
                        tile["image"] = json!({ "type": kind, "data": read.image.data });
                    }
                }
                Err(unattached) => busy = unattached.key == "busy",
            }
        }
        tiles.push(tile);
    }
    tiles
}

/// The longest result `load_file` reads: a file's base64 within the 30 MB limit, and the
/// JSON around it. The card offers to download a result past the job read's cut up to it.
const MAX_FILE_RESULT_CHARS: usize = MAX_SOURCE_CHARS + 1024;

/// One file of a finished run's result, for the card's Download button: `index` picks one of
/// a list. A file in object storage is read as the caller through the route the run page
/// downloads it with, so the same storage permission rules apply. The whole result is read,
/// past the job read's cut, holding a read slot.
pub(super) async fn load_file(ctx: &Ctx<'_>, args: &Value) -> ToolResult {
    use base64::Engine;
    let id = str_arg(args, "id")?;
    let index = args.get("index").and_then(Value::as_u64).unwrap_or(0) as usize;
    let _slot = read_slot().await.map_err(|busy| busy.why)?;
    let route = ctx.ws(&format!("jobs/completed/get_result/{}", enc(id)));
    let result: Value = match ctx.get_bytes(&route, MAX_FILE_RESULT_CHARS).await? {
        Some(bytes) => serde_json::from_slice(&bytes)
            .map_err(|_| format!("Run {id}'s result cannot be read."))?,
        None => return Err(format!("Run {id}'s result is {}.", too_large().why)),
    };
    let files = result_files(&result);
    let file = files
        .get(index)
        .filter(|file| file.downloadable())
        .ok_or_else(|| format!("File {index} of run {id}'s result cannot be downloaded."))?;
    let encode = |bytes: &[u8]| base64::engine::general_purpose::STANDARD.encode(bytes);
    let (name, mime_type, data) = match *file {
        ResultFile::S3 { key, storage, .. } => {
            let storage = storage
                .map(|s| format!("&storage={}", enc(s)))
                .unwrap_or_default();
            let route = ctx.ws(&format!(
                "job_helpers/download_s3_file?file_key={}{storage}",
                enc(key)
            ));
            let bytes = ctx
                .get_bytes(&route, MAX_SOURCE_BYTES)
                .await?
                .ok_or_else(|| format!("{key} is {}.", too_large().why))?;
            let mime_type = mime_guess::from_path(key).first_or_octet_stream();
            (
                file_name(key).to_string(),
                mime_type.to_string(),
                encode(&bytes),
            )
        }
        ResultFile::Inline { kind, data, name } => {
            let (extension, mime_type) = match kind {
                "png" => ("png", "image/png"),
                "jpeg" => ("jpg", "image/jpeg"),
                "gif" => ("gif", "image/gif"),
                "svg" => ("svg", "image/svg+xml"),
                "pdf" => ("pdf", "application/pdf"),
                _ => ("bin", "application/octet-stream"),
            };
            let (name, mime_type) = match name {
                Some(name) => {
                    let mime_type = mime_guess::from_path(name).first_or_octet_stream();
                    (file_name(name).to_string(), mime_type.to_string())
                }
                None => {
                    let stem = id.get(..8).unwrap_or(id);
                    (format!("{stem}.{extension}"), mime_type.to_string())
                }
            };
            let data = match kind {
                "svg" => encode(data.as_bytes()),
                _ => data.chars().filter(|c| !matches!(c, '\n' | '\r')).collect(),
            };
            (name, mime_type, data)
        }
    };
    let text = format!("{name} ({mime_type}), {} base64 characters.", data.len());
    ctx.set_view(
        "windmill/file",
        json!({ "name": name, "mime_type": mime_type, "data": data }),
    );
    Ok(text)
}

/// A swapped result read again by its one field `kind` if its text, `length` characters, is
/// within `max`: `None` when the result holds more than that field. A result past the card's
/// size is read holding a read slot, handed on to be kept through the image's copy.
async fn read_whole_image(
    ctx: &Ctx<'_>,
    id: &str,
    kind: &str,
    length: u64,
    max: usize,
) -> Result<Option<(Value, Option<ReadSlot>)>, Unattached> {
    if length > max as u64 + 64 {
        return Err(too_large());
    }
    let slot = match length > CARD_IMAGE_CHARS as u64 + 64 {
        true => Some(read_slot().await?),
        false => None,
    };
    let route = ctx.ws(&format!(
        "jobs/completed/get_result/{}?json_path={kind}",
        enc(id)
    ));
    let field = ctx.get(&route).await.map_err(|error| {
        unreadable(format!(
            "its read failed: {}",
            js_head(api_message(&error), 300)
        ))
    })?;
    // The field alone must be the whole result, as `card_image` requires: a result with more
    // keys is no image, and keeps its marker. The length is the result's text, in characters.
    let whole = json!({ kind: field });
    Ok((jsonb_text_len(&whole) == length).then_some((whole, slot)))
}

/// The length in characters of a value as PostgreSQL prints a jsonb: `", "` between items
/// and `": "` after keys. Key order, which jsonb changes, does not change it.
fn jsonb_text_len(value: &Value) -> u64 {
    let text = |v: &Value| serde_json::to_string(v).map_or(0, |t| t.chars().count() as u64);
    let separators = |n: usize| 2 * n.saturating_sub(1) as u64;
    match value {
        Value::Array(items) => {
            2 + separators(items.len()) + items.iter().map(jsonb_text_len).sum::<u64>()
        }
        Value::Object(map) => {
            2 + separators(map.len())
                + map
                    .iter()
                    .map(|(k, v)| text(&Value::String(k.clone())) + 2 + jsonb_text_len(v))
                    .sum::<u64>()
        }
        _ => text(value),
    }
}

// ============================================================================
// Images the model reads: a result Windmill draws as an image, attached to
// `get_run`'s answer when `Ctx::reads_images`.
// ============================================================================

/// The images one answer carries at most, and their bytes together.
const MAX_IMAGES: usize = 4;
const MAX_IMAGES_BYTES: usize = 2 * MAX_IMAGE_BYTES;

/// Where an image result's bytes are.
#[derive(Debug, PartialEq)]
enum ImageRef<'a> {
    /// Base64 in the result itself, under the kind its key names.
    Inline { kind: &'a str, data: &'a str },
    /// A file in the workspace's object storage.
    S3 { key: &'a str, storage: Option<&'a str> },
}

/// The images a result is, in the shapes the run page draws as one: `{png|jpeg|gif}` of
/// base64, a file in object storage with an image extension, or a list of such files.
fn image_refs(result: &Value) -> Vec<ImageRef<'_>> {
    match result.as_array() {
        // The run page lists files only when every item is one, up to 100 of them.
        Some(items)
            if items.len() <= 100
                && items
                    .iter()
                    .all(|item| item.is_object() && s3_file(item).is_some()) =>
        {
            items.iter().filter_map(s3_image).collect()
        }
        Some(_) => Vec::new(),
        None => inline_image(result)
            .or_else(|| s3_image(result))
            .into_iter()
            .collect(),
    }
}

/// The object storage file a value names, `{s3, storage?}` or `s3://<storage>/<key>`, as
/// its key and storage.
fn s3_file(value: &Value) -> Option<(&str, Option<&str>)> {
    let (key, storage) = match value {
        Value::String(uri) => {
            let (storage, key) = uri.strip_prefix("s3://")?.split_once('/')?;
            (key, Some(storage))
        }
        Value::Object(file) => (
            file.get("s3")?.as_str()?,
            file.get("storage").and_then(Value::as_str),
        ),
        _ => return None,
    };
    (!key.is_empty()).then_some((key, storage.filter(|s| !s.is_empty())))
}

fn s3_image(value: &Value) -> Option<ImageRef<'_>> {
    let (key, storage) = s3_file(value)?;
    has_image_extension(key).then_some(ImageRef::S3 { key, storage })
}

/// A one-key result's value as text, bare or as a file's `content`: how a script returns
/// an image or a page inline, as `{"png": "<base64>"}`.
fn single_file(result: &Value) -> Option<(&str, &str)> {
    let [(kind, value)] = result.as_object()?.iter().collect::<Vec<_>>()[..] else {
        return None;
    };
    let data = value
        .as_str()
        .or_else(|| value.get("content").and_then(Value::as_str))
        .filter(|d| !d.is_empty())?;
    Some((kind.as_str(), data))
}

fn is_base64(data: &str) -> bool {
    data.bytes()
        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'/' | b'=' | b'\n' | b'\r'))
}

fn inline_image(result: &Value) -> Option<ImageRef<'_>> {
    let (kind, data) = single_file(result)?;
    (matches!(kind, "png" | "jpeg" | "gif") && is_base64(data))
        .then_some(ImageRef::Inline { kind, data })
}

/// What `get_run` writes beside a result's images: under `key`, what became of them, and
/// for an inline image the label standing in for its base64, which tells the model nothing.
struct ImageNote {
    key: &'static str,
    text: String,
    label: Option<String>,
}

fn image_label(kind: &str) -> String {
    format!("{} image", kind.to_uppercase())
}

/// Attach the images `result` is, `entry` being its job's entry in the step tree, which
/// says what a result the job read swapped for a marker was. `None` for a result that is no
/// image. A failed read leaves its image out and says why; it never fails the answer.
async fn attach_result_images(
    ctx: &Ctx<'_>,
    job_id: &str,
    result: Option<&Value>,
    entry: Option<&Value>,
) -> Option<ImageNote> {
    let result = result?;
    let swapped = too_big_image(Some(result), entry).filter(|(kind, _)| *kind != "svg");
    let (label, total, reads) = match swapped {
        Some((kind, length)) => {
            let read = read_swapped_image(ctx, job_id, kind, length).await?;
            (Some(image_label(kind)), 1, vec![(None, read)])
        }
        None => {
            let refs = image_refs(result);
            let label = match refs.first()? {
                ImageRef::Inline { kind, .. } => Some(image_label(kind)),
                ImageRef::S3 { .. } => None,
            };
            // One after another, so an answer holds one of the server's read slots at a time.
            let mut reads = Vec::new();
            for image in refs.iter().take(MAX_IMAGES) {
                let name = match image {
                    ImageRef::S3 { key, .. } => Some(*key),
                    ImageRef::Inline { .. } => None,
                };
                reads.push((name, read_image(ctx, image).await));
            }
            (label, refs.len(), reads)
        }
    };
    let mut budget = MAX_IMAGES_BYTES;
    let outcomes: Vec<(Option<&str>, Result<Option<String>, String>)> = reads
        .into_iter()
        .map(|(name, read)| {
            let outcome = read.and_then(|Attachment { image, copy }| {
                let bytes = image.data.len() / 4 * 3;
                if bytes > budget {
                    let why = format!(
                        "this answer already carries {} MB of images",
                        MAX_IMAGES_BYTES as f64 / 1e6
                    );
                    return Err(Unattached { key: "too_large", why });
                }
                budget -= bytes;
                ctx.images.lock().unwrap().push(image);
                Ok(copy.map(|copy| copy.to_string()))
            });
            // Only an object storage file is named, by its key.
            let source = if name.is_some() { "s3" } else { "inline" };
            let key = match &outcome {
                Ok(Some(_)) => "copy",
                Ok(None) => source,
                Err(skip) => skip.key,
            };
            windmill_common::feature_usage::log_feature_usage(
                ctx.usage_feature(),
                "result_image",
                key,
            );
            (name, outcome.map_err(|skip| skip.why))
        })
        .collect();
    Some(ImageNote {
        key: if result.is_array() {
            "result_images"
        } else {
            "result_image"
        },
        text: image_note_text(&outcomes, total, result.is_array()),
        label,
    })
}

fn image_note_text(
    outcomes: &[(Option<&str>, Result<Option<String>, String>)],
    total: usize,
    listed: bool,
) -> String {
    if !listed {
        return match outcomes.first().map(|(_, outcome)| outcome) {
            Some(Err(why)) => format!("not attached: {why}"),
            Some(Ok(Some(copy))) => format!("attached as {copy}"),
            _ => "attached".to_string(),
        };
    }
    let attached = outcomes.iter().filter(|(_, o)| o.is_ok()).count();
    let mut text = format!("{attached} of {total} images attached");
    for (name, outcome) in outcomes {
        if let Ok(Some(copy)) = outcome {
            text.push_str(&format!("; {} as {copy}", name.unwrap_or("image")));
        }
    }
    let failed: Vec<String> = outcomes
        .iter()
        .filter_map(|(name, outcome)| {
            let why = outcome.as_ref().err()?;
            Some(format!("{} ({why})", name.unwrap_or("image")))
        })
        .collect();
    if !failed.is_empty() {
        text.push_str(&format!("; not attached: {}", failed.join(", ")));
    }
    if total > outcomes.len() {
        text.push_str(&format!(
            "; an answer carries at most {MAX_IMAGES}, the rest are on the run page"
        ));
    }
    text
}

/// One image as the model is handed it, or why not.
async fn read_image(ctx: &Ctx<'_>, image: &ImageRef<'_>) -> Result<Attachment, Unattached> {
    match *image {
        ImageRef::Inline { data, .. } => decode_inline_image(data, None, MODEL_FIT).await,
        ImageRef::S3 { key, storage } => read_s3_image(ctx, key, storage, MODEL_FIT).await,
    }
}

/// An inline image the job read swapped for a marker, read again by its one field. `None`
/// when the result holds more than that field, and so is no image.
async fn read_swapped_image(
    ctx: &Ctx<'_>,
    job_id: &str,
    kind: &str,
    length: u64,
) -> Option<Result<Attachment, Unattached>> {
    let (whole, slot) = match read_whole_image(ctx, job_id, kind, length, MAX_SOURCE_CHARS).await {
        Ok(whole) => whole?,
        Err(skip) => return Some(Err(skip)),
    };
    Some(match inline_image(&whole) {
        Some(ImageRef::Inline { data, .. }) => decode_inline_image(data, slot, MODEL_FIT).await,
        _ => Err(not_image("its content is not base64")),
    })
}

/// The images of a finished step's result. Its entry carries the whole result when it is
/// short, and only its head otherwise.
async fn step_images(ctx: &Ctx<'_>, job_id: &str, entry: &Value) -> Option<ImageNote> {
    let prefix = entry["result_prefix"].as_str()?;
    let whole = entry["result_length"]
        .as_u64()
        .is_none_or(|length| length == prefix.chars().count() as u64);
    let result = match whole {
        true => serde_json::from_str(prefix).ok()?,
        false => json!(TOO_BIG),
    };
    attach_result_images(ctx, job_id, Some(&result), Some(entry)).await
}

/// What a run tool adds about a result only `get_run` attaches: an image, or a result too
/// big to show, which may be one.
fn image_hint(id: &str, result: Option<&Value>) -> Option<String> {
    let result = result?;
    if result == TOO_BIG {
        return Some(format!(
            "\n\nThe result is too large to show here. If it is an image, get_run with id=\"{id}\" attaches it."
        ));
    }
    if image_refs(result).is_empty() {
        return None;
    }
    Some(match result.is_array() {
        true => format!("\n\nThe result lists images: call get_run with id=\"{id}\" to see them."),
        false => format!("\n\nThe result is an image: call get_run with id=\"{id}\" to see it."),
    })
}

/// The end of a job's log, read without the rest of it: an offset past the end returns
/// no log but where it ends, and a second read starts just before that. A log grows as long
/// as its job runs, and the card asks again on every refresh. The result stream's offset is
/// past its end too, or each read would carry the whole stream. Also says whether the log
/// goes back further.
async fn log_tail(ctx: &Ctx<'_>, job: &str, chars: i64) -> Option<(String, bool)> {
    let update = |offset: i64| {
        ctx.ws(&format!(
            "jobs_u/getupdate/{}?log_offset={offset}&stream_offset={}",
            enc(job),
            i32::MAX
        ))
    };
    let end = ctx.get(&update(i32::MAX as i64)).await.ok()?["log_offset"].as_i64()?;
    // Offsets count from 1, and `end` is one past the last character.
    let start = (end - chars).max(1);
    let tail = ctx.get(&update(start)).await.ok()?;
    tail["new_logs"]
        .as_str()
        .map(|logs| (logs.to_string(), start > 1))
}

/// The card of one run: what `get_run` hands it, under a one-line answer, since the model
/// shows a run it already read.
pub(super) async fn show_run(ctx: &Ctx<'_>, args: &Value) -> ToolResult {
    let id = str_arg(args, "id")?;
    read_run(ctx, args, true).await?;
    let Some((_, Value::Object(mut run))) = ctx.view.lock().unwrap().take() else {
        return Err(format!("Run {id} could not be read."));
    };
    // A run knows its path alone: the card names it as an item does, by its summary.
    let get = match run.get("job_kind").and_then(Value::as_str) {
        Some("script") => Some("scripts/get/p"),
        Some("flow") => Some("flows/get"),
        _ => None,
    };
    if let (Some(get), Some(path)) = (get, run.get("path").and_then(Value::as_str)) {
        let route = ctx.ws(&format!("{get}/{}", path_enc(path)));
        if let Ok(item) = ctx.get(&route).await {
            if let Some(summary) = item["summary"].as_str().filter(|s| !s.is_empty()) {
                run.insert("summary".into(), summary.into());
            }
        }
    }
    let text = run_text(&run);
    ctx.set_view("windmill/run", Value::Object(run));
    Ok(text)
}

/// Result or log head a show tool's text carries: the rest stays in the card.
const TEXT_PREVIEW_CHARS: usize = 300;

fn is_finished(status: &str) -> bool {
    !matches!(status, "running" | "queued" | "suspended")
}

/// "1.2 s", "3 min 05 s": a run's duration as the run page reads it.
fn duration_text(ms: f64) -> String {
    match ms {
        ms if ms < 1000.0 => format!("{ms:.0} ms"),
        ms if ms < 120_000.0 => format!("{:.1} s", ms / 1000.0),
        ms => {
            let s = (ms / 1000.0).round() as u64;
            format!("{} min {:02} s", s / 60, s % 60)
        }
    }
}

/// What ran, from a run's card: `bash preview`, `python3 script f/x/y "Sync users"`.
fn run_kind_text(run: &Map<String, Value>) -> String {
    let text = |key: &str| {
        run.get(key)
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
    };
    let kind = match text("job_kind").unwrap_or("job") {
        "flowpreview" => "flow preview",
        kind => kind,
    };
    let mut out = match text("language").filter(|_| kind != "flow" && kind != "flow preview") {
        Some(language) => format!("{language} {kind}"),
        None => kind.to_string(),
    };
    if !kind.contains("preview") {
        if let Some(path) = text("path") {
            out.push_str(&format!(" {path}"));
        }
        if let Some(summary) = text("summary") {
            out.push_str(&format!(" \"{summary}\""));
        }
    }
    out
}

fn run_text(run: &Map<String, Value>) -> String {
    let text = |key: &str| {
        run.get(key)
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
    };
    let id = text("id").unwrap_or_default();
    let status = text("status").unwrap_or("running");
    let finished = is_finished(status);
    let took = run
        .get("duration_ms")
        .and_then(Value::as_f64)
        .filter(|_| finished)
        .map(|ms| format!(" in {}", duration_text(ms)))
        .unwrap_or_default();
    let by = text("created_by")
        .map(|who| format!(", by {who}"))
        .unwrap_or_default();
    let mut lines = vec![format!(
        "Run {id}: {status}{took} ({}{by}).",
        run_kind_text(run)
    )];
    let preview = if finished {
        let label = if matches!(status, "failure" | "canceled") {
            "Error"
        } else {
            "Result"
        };
        text("result").map(|r| (label, r))
    } else {
        text("live_log").map(|log| ("Last log", log))
    };
    if let Some((label, value)) = preview {
        let head = js_head(value, TEXT_PREVIEW_CHARS);
        let flag = |key: &str| run.get(key) == Some(&Value::Bool(true));
        let cut = head.len() < value.len()
            || if finished {
                value != TOO_BIG_TEXT && flag("result_cut")
            } else {
                flag("live_log_cut")
            };
        lines.push(format!("{label}: {head}{}", if cut { "…" } else { "" }));
    }
    if let Some(url) = text("url") {
        lines.push(format!("Open: {url}"));
    }
    lines.push(if finished {
        super::views::CARD_NOTE.to_string()
    } else {
        "This text is the run's state when show_run was called and does not update. Where the client draws cards, the card refreshes itself until the run finishes. To check on the run, call get_run, not show_run again.".to_string()
    });
    lines.join("\n")
}

/// A count by status, then one line per run.
fn runs_text(runs: &[Value]) -> String {
    let mut counts: Vec<(&str, usize)> = Vec::new();
    for run in runs {
        let status = run["status"].as_str().unwrap_or("running");
        match counts.iter_mut().find(|(s, _)| *s == status) {
            Some((_, n)) => *n += 1,
            None => counts.push((status, 1)),
        }
    }
    let counts: Vec<String> = counts.iter().map(|(s, n)| format!("{n} {s}")).collect();
    let mut lines = vec![if counts.is_empty() {
        "0 run(s).".to_string()
    } else {
        format!("{} run(s): {}.", runs.len(), counts.join(", "))
    }];
    for run in runs {
        let what = run["path"]
            .as_str()
            .filter(|p| !p.is_empty())
            .or(run["job_kind"].as_str())
            .unwrap_or("job");
        lines.push(format!(
            "- {} {what} {} {}",
            run["id"].as_str().unwrap_or_default(),
            run["status"].as_str().unwrap_or("running"),
            run["url"].as_str().unwrap_or_default()
        ));
    }
    lines.join("\n")
}

/// Runs `show_runs` draws at most: each is one job read.
const MAX_RUNS_SHOWN: usize = 20;

pub(super) async fn show_runs(ctx: &Ctx<'_>, args: &Value) -> ToolResult {
    let ids: Vec<&str> = args
        .get("ids")
        .and_then(Value::as_array)
        .map(|ids| ids.iter().filter_map(Value::as_str).collect())
        .unwrap_or_default();
    if ids.is_empty() {
        return Err("ids is required: the runs to show, from list_runs.".to_string());
    }
    let shown = &ids[..ids.len().min(MAX_RUNS_SHOWN)];
    let routes: Vec<String> = shown
        .iter()
        .map(|id| ctx.ws(&format!("jobs_u/get/{}?no_logs=true&no_code=true", enc(id))))
        .collect();
    let jobs = futures::future::join_all(routes.iter().map(|route| ctx.get(route))).await;
    let mut runs = Vec::new();
    let mut missing = Vec::new();
    for (id, job) in shown.iter().zip(jobs) {
        match job {
            Ok(job) => {
                let mut run = run_card(id, Some(&job));
                // A table row draws neither: an image would ride along unseen.
                run.remove("result");
                run.remove("image");
                run.insert(
                    "url".into(),
                    ctx.page_url(&format!("/run/{}", enc(id))).into(),
                );
                runs.push(Value::Object(run));
            }
            Err(_) => missing.push(*id),
        }
    }
    ctx.set_view(
        "windmill/runs",
        json!({ "workspace": ctx.w_id, "runs": runs, "url": ctx.page_url("/runs") }),
    );
    let mut text = runs_text(&runs);
    if ids.len() > shown.len() {
        text.push_str(&format!("\nOnly the first {MAX_RUNS_SHOWN} are shown."));
    }
    if !missing.is_empty() {
        text.push_str(&format!("\nNot found: {}.", missing.join(", ")));
    }
    text.push_str("\nShown as a table where the client draws cards.");
    Ok(text)
}

/// Result head the run card shows; the full result is one click away on the run page.
const CARD_RESULT_CHARS: usize = 1500;
/// A loop's iterations the card lists, the latest ones: the rest are on the run page.
const CARD_ITERATIONS: usize = 10;
/// The most base64 the card draws an image from: every refresh of the card carries it
/// again. A larger image is drawn from a JPEG copy, a larger SVG named and linked.
const CARD_IMAGE_CHARS: usize = 1_000_000;
const CARD_FIT: Fit = Fit { max_bytes: CARD_IMAGE_CHARS / 4 * 3, copy_side: 1600 };
/// What the job read returns in place of a result too big to send.
const TOO_BIG: &str = "WINDMILL_TOO_BIG";
/// The card's `result` for a result too large to store.
const TOO_BIG_TEXT: &str = "Too large to show here.";
const CARD_STEP_RESULT_CHARS: usize = 300;
const CARD_ARGS_CHARS: usize = 4000;
const CARD_LOG_CHARS: i64 = 3000;

/// Hand the run card the run `id`, read as `job` (`None` while it is still running), with
/// `extra` fields beside it.
fn report_run(ctx: &Ctx<'_>, id: &str, job: Option<&Value>, extra: Map<String, Value>) {
    let mut run = run_card(id, job);
    run.extend(extra);
    run.insert("workspace".into(), ctx.w_id.into());
    run.insert(
        "url".into(),
        ctx.page_url(&format!("/run/{}", enc(id))).into(),
    );
    // `cancel_job` writes: a token that cannot call it gets no Cancel button.
    run.insert(
        "can_cancel".into(),
        matches!(ctx.access, super::SessionAccess::Full).into(),
    );
    ctx.set_view("windmill/run", Value::Object(run));
}

/// A flow run's top-level steps for the card's details, grouped as the model reads them:
/// a loop as its iteration counts, a parallel step as its branches, a retry as its attempts.
fn card_steps(entries: &[Value], job: &Value) -> Vec<Value> {
    if entries.is_empty() {
        return Vec::new();
    }
    let mut tree = RunTree::new(entries);
    tree.card_iterations = Some(CARD_ITERATIONS);
    let mut steps = tree.shape_children(0, (CARD_STEP_RESULT_CHARS, CARD_STEP_RESULT_CHARS));
    let mut modules = HashMap::new();
    collect_modules(&job["raw_flow"], &mut modules);
    name_steps(&mut steps, &modules);
    // Which branch a top-level branch-one step took, or side a try/catch ended on, which only the
    // flow's status says.
    for status in job["flow_status"]["modules"]
        .as_array()
        .into_iter()
        .flatten()
    {
        let chosen = &status["branch_chosen"];
        let Some(step) = steps.iter_mut().find(|s| s["step"] == status["id"]) else {
            continue;
        };
        let is_trycatch = modules
            .get(status["id"].as_str().unwrap_or_default())
            .is_some_and(|m| m["value"]["type"] == "trycatch");
        let taken = match (chosen["type"].as_str(), chosen["branch"].as_u64()) {
            (Some("default"), _) if is_trycatch => "Try".to_string(),
            (Some("branch"), _) if is_trycatch => "Catch".to_string(),
            (Some("default"), _) => "Default branch".to_string(),
            (Some("branch"), Some(i)) => modules
                .get(status["id"].as_str().unwrap_or_default())
                .and_then(|m| m["value"]["branches"][i as usize]["summary"].as_str())
                .filter(|s| !s.is_empty())
                .map_or_else(|| format!("Branch {}", i + 1), str::to_string),
            _ => continue,
        };
        step["branch_taken"] = taken.into();
    }
    steps
}

/// What the card says of a run's agents, from the flow's status: the tool each call ran, an
/// approval or a question one of them waits on, and whether the run is a saved agent's.
fn agent_card(job: &Value, steps: &mut Vec<Value>) -> Map<String, Value> {
    let mut out = Map::new();
    let mut tools = HashMap::new();
    for status in job["flow_status"]["modules"]
        .as_array()
        .into_iter()
        .flatten()
    {
        let actions = status["agent_actions"]
            .as_array()
            .map(Vec::as_slice)
            .unwrap_or_default();
        for action in actions {
            if let (Some(job), Some(name)) =
                (action["job_id"].as_str(), action["function_name"].as_str())
            {
                tools.insert(job.to_string(), name.to_string());
            }
        }
        // A request is answered once its `agent_actions_success` entry is written.
        let answered = status["agent_actions_success"]
            .as_array()
            .map_or(0, Vec::len);
        let waiting = actions.iter().enumerate().rev().find(|(i, a)| {
            *i >= answered && matches!(a["type"].as_str(), Some("approval" | "question"))
        });
        // A run canceled or timed out while waiting keeps the request unanswered: only a run
        // still going waits on it.
        if let Some((_, waiting)) = waiting.filter(|_| job.get("success").is_none()) {
            out.entry("waiting").or_insert_with(|| waiting.clone());
        }
    }
    name_tool_calls(steps, &tools);
    let modules = job["raw_flow"]["modules"].as_array();
    if modules.is_some_and(|m| m.len() == 1 && m[0]["id"] == crate::agent_runs::AGENT_NODE_ID) {
        out.insert("agent_run".into(), true.into());
        // Its one step is internal: the run's steps are its tool calls.
        if let [root] = &mut steps[..] {
            let calls = root.get_mut("steps").map(Value::take);
            *steps = calls
                .and_then(|c| serde_json::from_value(c).ok())
                .unwrap_or_default();
        }
    }
    out
}

fn name_tool_calls(steps: &mut [Value], tools: &HashMap<String, String>) {
    for step in steps {
        if let Some(name) = step["job_id"].as_str().and_then(|job| tools.get(job)) {
            step["tool"] = name.clone().into();
        }
        for key in ["branches", "iterations_shown", "steps"] {
            if let Some(children) = step.get_mut(key).and_then(Value::as_array_mut) {
                name_tool_calls(children, tools);
            }
        }
    }
}

/// A flow's modules by id, at any depth, for the card to name its steps as Windmill's graph
/// does: by summary, else by kind.
fn collect_modules<'a>(value: &'a Value, out: &mut HashMap<&'a str, &'a Value>) {
    let visit = |module: &'a Value, out: &mut HashMap<&'a str, &'a Value>| {
        if let Some(id) = module["id"].as_str() {
            out.insert(id, module);
        }
        collect_modules(&module["value"], out);
    };
    for key in ["modules", "default", "try", "catch"] {
        for module in value[key].as_array().into_iter().flatten() {
            visit(module, out);
        }
    }
    for branch in value["branches"].as_array().into_iter().flatten() {
        collect_modules(branch, out);
    }
    for key in ["failure_module", "preprocessor_module"] {
        if value[key].is_object() {
            visit(&value[key], out);
        }
    }
}

/// Puts each step's summary and module kind on it, the steps of iterations and branches
/// included; an iteration or a branch is named by its place, so it gets neither.
fn name_steps(steps: &mut [Value], modules: &HashMap<&str, &Value>) {
    for step in steps {
        let id = step["step"].as_str().unwrap_or_default();
        if let Some(module) = modules.get(id.rsplit('/').next().unwrap_or(id)) {
            if let Some(summary) = module["summary"].as_str().filter(|s| !s.is_empty()) {
                step["summary"] = summary.into();
            }
            let value = &module["value"];
            step["module"] = json!({
                "type": value["type"],
                "language": value["language"],
                "parallel": value["parallel"],
                "path": value["path"],
            });
            // A branch is named by its summary, as the graph names it.
            for (part, branch) in step
                .get_mut("branches")
                .and_then(Value::as_array_mut)
                .into_iter()
                .flatten()
                .zip(value["branches"].as_array().into_iter().flatten())
            {
                if let Some(summary) = branch["summary"].as_str().filter(|s| !s.is_empty()) {
                    part["summary"] = summary.into();
                }
            }
            // An inner flow's steps are its own flow's modules, which this one does not hold.
            if value["type"] == "flow" {
                continue;
            }
        }
        // `get_mut`: indexing a value mutably would add the keys it looks for.
        for key in ["branches", "iterations_shown"] {
            for part in step
                .get_mut(key)
                .and_then(Value::as_array_mut)
                .into_iter()
                .flatten()
            {
                if let Some(children) = part.get_mut("steps").and_then(Value::as_array_mut) {
                    name_steps(children, modules);
                }
            }
        }
        if let Some(children) = step.get_mut("steps").and_then(Value::as_array_mut) {
            name_steps(children, modules);
        }
    }
}

/// A result Windmill shows as a file, an image, a page or a map, named for the card: its
/// content (often base64) is no use cut to the card's head, and the run page shows it.
fn describe_result(result: &Value) -> Option<String> {
    let s3 = |value: &Value| value.get("s3").and_then(Value::as_str).map(str::to_string);
    if let Some(items) = result.as_array().filter(|a| !a.is_empty()) {
        return items
            .iter()
            .all(|item| s3(item).is_some())
            .then(|| format!("{} files in object storage", items.len()));
    }
    let object = result.as_object()?;
    if let Some(path) = s3(result) {
        return Some(format!("File {path} in object storage"));
    }
    if let Some(name) = object
        .get("filename")
        .and_then(Value::as_str)
        .filter(|_| object.contains_key("file"))
    {
        return Some(format!("File {name}"));
    }
    let [(key, _)] = object.iter().collect::<Vec<_>>()[..] else {
        return None;
    };
    Some(match key.as_str() {
        "png" | "jpeg" | "gif" => format!("{} image", key.to_uppercase()),
        "svg" => "SVG image".to_string(),
        "pdf" => "PDF document".to_string(),
        "file" => "File".to_string(),
        "html" => "HTML page".to_string(),
        "map" => "Map".to_string(),
        _ => return None,
    })
}

/// An image result as Windmill draws it, for the card to draw too: base64 for PNG, JPEG and
/// GIF, the markup itself for SVG, either bare or as a file's `content`.
fn card_image(result: &Value) -> Option<Value> {
    let (kind, data) = single_file(result).filter(|(_, data)| data.len() <= CARD_IMAGE_CHARS)?;
    match kind {
        "png" | "jpeg" | "gif" if is_base64(data) => Some(json!({ "type": kind, "data": data })),
        "svg" => Some(json!({ "type": "svg", "data": data })),
        _ => None,
    }
}

/// The envelope an AI agent step returns (`AIAgentResult`): its answer and its conversation,
/// and nothing a script would also return.
fn is_agent_envelope(result: &Value) -> bool {
    const KEYS: [&str; 5] = ["output", "messages", "usage", "wm_stream", "reasoning"];
    result.as_object().is_some_and(|o| {
        o.contains_key("output")
            && o.get("messages").is_some_and(Value::is_array)
            && o.keys().all(|k| KEYS.contains(&k.as_str()))
    })
}

/// What the run card draws of a run: its summary, the head of its result (a failure's
/// message alone), and a running flow's top-level step.
fn run_card(id: &str, job: Option<&Value>) -> Map<String, Value> {
    let mut run = job.map(summarize_run).unwrap_or_default();
    run.insert("id".into(), id.into());
    run.entry("status").or_insert("running".into());
    if let Some(job) = job {
        if let Some(language) = job.get("language").filter(|l| l.is_string()) {
            run.insert("language".into(), language.clone());
        }
        let too_big = job.get("result").is_some_and(|r| r == TOO_BIG);
        let result = job.get("result").filter(|r| !r.is_null() && !too_big);
        // An agent returns its answer inside the envelope of its conversation: the card shows
        // the answer, and how many tools it called and tokens it used.
        let envelope = result.filter(|r| is_agent_envelope(r));
        if let Some(envelope) = envelope {
            let calls = envelope["messages"]
                .as_array()
                .map_or(0, |m| m.iter().filter(|m| m["role"] == "tool").count());
            run.insert("agent_tool_calls".into(), calls.into());
            if let Some(tokens) = envelope["usage"]["total_tokens"].as_u64() {
                run.insert("agent_tokens".into(), tokens.into());
            }
        }
        let result = envelope.map(|e| &e["output"]).or(result);
        if too_big {
            run.insert("result".into(), TOO_BIG_TEXT.into());
            run.insert("result_cut".into(), true.into());
        }
        let error = result
            .map(|r| &r["error"])
            .filter(|e| e["message"].is_string() && job.get("success") == Some(&json!(false)));
        // An error reads as Windmill shows it: `name: message`, then its stack.
        if let Some(stack) = error
            .and_then(|e| e["stack"].as_str())
            .filter(|s| !s.is_empty())
        {
            run.insert("stack".into(), js_head(stack, CARD_RESULT_CHARS).into());
        }
        let described = result.filter(|_| error.is_none()).and_then(describe_result);
        if let Some(label) = &described {
            run.insert("result_kind".into(), "file".into());
            run.insert("result".into(), label.clone().into());
            if let Some(image) = result.and_then(card_image) {
                run.insert("image".into(), image);
            }
        } else if let Some(text) = error
            .map(|e| match e["name"].as_str().filter(|n| !n.is_empty()) {
                Some(name) => format!("{name}: {}", e["message"].as_str().unwrap_or_default()),
                None => e["message"].as_str().unwrap_or_default().to_string(),
            })
            .or_else(|| {
                // Markdown is shown as its text.
                let markdown = result
                    .and_then(|r| r.get("markdown"))
                    .and_then(Value::as_str);
                markdown
                    .map(String::from)
                    .or_else(|| result.map(|r| format_result(Some(r))))
            })
        {
            let head = js_head(&text, CARD_RESULT_CHARS);
            if head.len() < text.len() {
                run.insert("result_cut".into(), true.into());
            }
            run.insert("result".into(), head.into());
        }
        // The arguments it ran with, as the model reads them in `get_run`; past the card's
        // size the run page has them.
        if let Some(args) = job
            .get("args")
            .filter(|a| a.as_object().is_some_and(|o| !o.is_empty()))
        {
            if js_len(&args.to_string()) <= CARD_ARGS_CHARS {
                run.insert("args".into(), args.clone());
            } else {
                run.insert("args_cut".into(), true.into());
            }
        }
        // 1-based, of how many: `step` already points past the last module once it is done.
        let status = &job["flow_status"];
        if let Some(modules) = status["modules"]
            .as_array()
            .filter(|_| job.get("success").is_none())
        {
            let step = status["step"].as_u64().unwrap_or(0) as usize;
            run.insert("steps".into(), modules.len().into());
            run.insert("step".into(), (step + 1).min(modules.len()).into());
            if let Some(step_id) = modules.get(step).and_then(|m| m.get("id")) {
                run.insert("step_id".into(), step_id.clone());
            }
            // How far into its loop or its branches the current step is. Run in parallel, its
            // index only counts what started, so what finished is said instead.
            let module = modules.get(step).unwrap_or(&Value::Null);
            let iterator = &module["iterator"];
            let iterations = iterator["itered_len"]
                .as_u64()
                .or_else(|| iterator["itered"].as_array().map(|a| a.len() as u64));
            let done = (module["parallel"] == Value::Bool(true)).then(|| {
                module["flow_jobs_success"]
                    .as_array()
                    .map_or(0, |a| a.iter().filter(|v| !v.is_null()).count())
            });
            let progress = match (iterator["index"].as_u64(), iterations, done) {
                (_, Some(n), Some(done)) if n > 0 => Some(format!("{done} of {n} iterations done")),
                (Some(i), Some(n), None) if n > 0 => {
                    Some(format!("iteration {} of {n}", (i + 1).min(n)))
                }
                _ => match (
                    module["branchall"]["branch"].as_u64(),
                    module["branchall"]["len"].as_u64(),
                    done,
                ) {
                    (_, Some(n), Some(done)) if n > 0 => {
                        Some(format!("{done} of {n} branches done"))
                    }
                    (Some(b), Some(n), None) if n > 0 => {
                        Some(format!("branch {} of {n}", (b + 1).min(n)))
                    }
                    _ => None,
                },
            };
            if let Some(progress) = progress {
                run.insert("step_progress".into(), progress.into());
            }
        }
    }
    run
}

/// A run as `get_run` reports it: its summary, args, result and logs around the step
/// tree. `logs` is the log read's own outcome, so a failed read is told apart from an
/// empty log. `images` says what became of the images the result is.
fn shape_run(
    id: &str,
    job: &Value,
    logs: Result<String, String>,
    results: &Value,
    images: Option<&ImageNote>,
) -> String {
    let mut run = summarize_run(job);
    run.shift_remove("id");
    // Why a run ended badly.
    for (key, source) in [
        ("canceled_by", "canceled_by"),
        ("canceled_reason", "canceled_reason"),
        ("mem_peak_kb", "mem_peak"),
    ] {
        if let Some(value) = job.get(source).filter(|v| truthy(Some(v))) {
            run.insert(key.into(), value.clone());
        }
    }
    // A successful read always carries the job itself as the root entry, so no entries
    // means the read failed, and nothing else would name the run.
    if results["entries"].as_array().is_none_or(Vec::is_empty) {
        run.insert("job_id".into(), id.into());
        run.insert("steps_unavailable".into(), true.into());
    }
    // The server swaps a payload too big to send for a marker, each field in its own
    // form. That is reported, and fetched around only for an image the model is handed:
    // otherwise the result keeps the head the step tree carries.
    if let Some(job_args) = job.get("args").filter(|a| truthy(Some(a))) {
        let too_big = job_args
            .as_object()
            .is_some_and(|o| o.len() == 1 && o.get("reason") == Some(&json!("WINDMILL_TOO_BIG")));
        if too_big {
            run.insert("args_truncated".into(), true.into());
        } else {
            run.insert("args".into(), cap(&stringify(job_args), false).into());
        }
    }
    if let Some(result) = job.get("result") {
        match images.and_then(|note| note.label.as_deref()) {
            Some(label) => {
                run.insert("result".into(), label.into());
            }
            None if result == TOO_BIG => {
                run.insert("result_truncated".into(), true.into());
            }
            None => {
                run.insert("result".into(), cap(&stringify(result), false).into());
            }
        }
        if let Some(note) = images {
            run.insert(note.key.into(), note.text.clone().into());
        }
    }
    let logs = match logs {
        Err(_) => LOGS_UNREADABLE.to_string(),
        Ok(logs) if logs.trim().is_empty() => "No logs for this run.".to_string(),
        Ok(logs) => cap(&logs, true),
    };
    run.insert("logs".into(), logs.into());
    shape_flow_run_tree(results, &run)
}

/// The job a step address resolved to, once it finished: what the card renders.
fn finished_step_job(response: &Value) -> Option<&str> {
    if response["step_error"]
        .as_str()
        .is_some_and(|e| !e.is_empty())
    {
        return None;
    }
    let entry = response["entries"].get(0)?;
    let status = entry["status"].as_str().unwrap_or_default();
    if matches!(status, "running" | "queued" | "suspended") {
        return None;
    }
    entry["job_id"].as_str()
}

/// One step's result in full, from the single entry the server resolved its address to.
/// `images` says what became of the images the result is.
fn step_result(response: &Value, step: &str, images: Option<&ImageNote>) -> String {
    if let Some(error) = response["step_error"].as_str().filter(|e| !e.is_empty()) {
        let hidden = if truthy(response.get("scope_filtered")) {
            " (Steps running on tags outside your token’s scope are hidden.)"
        } else {
            ""
        };
        return format!("{error}{hidden}");
    }
    let Some(entry) = response["entries"].get(0) else {
        return "No jobs found for this run.".to_string();
    };
    let job_id = entry["job_id"].as_str().unwrap_or_default();
    let status = entry["status"].as_str().unwrap_or_default();
    if matches!(status, "running" | "queued" | "suspended") {
        return format!("Step \"{step}\" (job {job_id}) has not completed yet — status: {status}.");
    }
    let Some(prefix) = entry["result_prefix"].as_str() else {
        return format!("Step \"{step}\" (job {job_id}, {status}) has no recorded result.");
    };
    let received = prefix.chars().count() as u64;
    let total = entry["result_length"].as_u64().unwrap_or(received);
    let truncated = if total > received {
        format!("\n… (result truncated: {total} chars total)")
    } else {
        String::new()
    };
    let mut body = match images.and_then(|note| note.label.as_deref()) {
        Some(label) => label.to_string(),
        None => format!("{prefix}{truncated}"),
    };
    if let Some(note) = images {
        body.push_str(&format!("\n\n{}: {}", note.key, note.text));
    }
    format!("Step \"{step}\" (job {job_id}, {status}) result:\n{body}")
}

#[cfg(test)]
mod tests {
    use super::*;

    // A workflow as code may hand over its form as a bare field map: read as a schema with no
    // `properties`, it would be approved past with empty values.
    #[test]
    fn approval_form_reads_every_shape_the_approval_page_does() {
        let fields = json!({ "budget": { "type": "number" } });
        let as_form = json!({ "properties": fields, "order": ["budget"] });
        assert_eq!(approval_form(&fields), as_form);
        assert_eq!(approval_form(&json!({ "schema": fields })), as_form);
        let flow = json!({ "schema": { "properties": fields, "required": ["budget"] } });
        assert_eq!(approval_form(&flow), flow["schema"]);
        assert_eq!(approval_form(&Value::Null), Value::Null);
        assert_eq!(approval_form(&json!({})), json!({}));
    }

    // The text is all a client that draws no card shows of a run: it must carry the outcome
    // and the link, and a running run must not invite the model to poll by showing it again.
    #[test]
    fn show_run_text_summarizes_the_card() {
        let card = |v: Value| v.as_object().unwrap().clone();
        let done = card(json!({
            "id": "01a2", "status": "success", "duration_ms": 60123, "job_kind": "preview",
            "language": "bash", "created_by": "admin", "result": "done after 60 s",
            "url": "https://wm.test/run/01a2?workspace=cards", "logs": "a log line",
        }));
        assert_eq!(
            run_text(&done),
            "Run 01a2: success in 60.1 s (bash preview, by admin).\n\
             Result: done after 60 s\n\
             Open: https://wm.test/run/01a2?workspace=cards\n\
             Shown as a card where the client draws cards."
        );
        let failed = card(json!({
            "id": "01a3", "status": "failure", "duration_ms": 1500, "job_kind": "script",
            "language": "python3", "path": "f/x/sync", "summary": "Sync users",
            "result": format!("TypeError: {}", "x".repeat(400)),
        }));
        let text = run_text(&failed);
        assert!(text.starts_with(
            "Run 01a3: failure in 1.5 s (python3 script f/x/sync \"Sync users\").\nError: TypeError: xxx"
        ));
        assert!(text.contains("x…\n"), "{text}");
        let running = card(json!({
            "id": "01a4", "status": "running", "duration_ms": 10, "job_kind": "flow",
            "path": "f/x/etl", "live_log": "step 2", "result": "stale",
        }));
        let text = run_text(&running);
        assert!(text.starts_with("Run 01a4: running (flow f/x/etl).\nLast log: step 2\n"));
        assert!(
            text.ends_with(
                "This text is the run's state when show_run was called and does not update. \
                 Where the client draws cards, the card refreshes itself until the run finishes. \
                 To check on the run, call get_run, not show_run again."
            ),
            "{text}"
        );
    }

    // The chat settles a run's arguments in the browser with `job_args.ts`, read against the
    // same cases by `runArgsCases.test.ts`.
    #[test]
    fn run_args_match_the_shared_cases() {
        let cases: Value = serde_json::from_str(include_str!("run_args_cases.json")).unwrap();
        for case in cases["cases"].as_array().unwrap() {
            let name = case["name"].as_str().unwrap();
            let schema = &case["schema"];
            let args = case["args"].as_object().cloned().unwrap();
            if let Some(expected) = case.get("declared") {
                let (kept, undeclared) = drop_undeclared_args(args.clone(), schema);
                assert_eq!(Value::Object(kept), expected["args"], "{name}");
                assert_eq!(json!(undeclared), expected["undeclared"], "{name}");
            }
            if let Some(expected) = case.get("disabled_defaults") {
                let mut settled = args.clone();
                let reset = enforce_disabled_defaults(&mut settled, schema);
                assert_eq!(Value::Object(settled), expected["args"], "{name}");
                assert_eq!(json!(reset), expected["reset"], "{name}");
            }
            if let Some(expected) = case.get("secrets") {
                let pending = secrets_to_mint(&args, schema);
                let mut stored: Vec<String> = pending
                    .iter()
                    .map(|(_, prefix, value)| secret_text(prefix, value))
                    .collect();
                stored.sort();
                assert_eq!(json!(stored), expected["stored"], "{name}");
                let minted = pending
                    .into_iter()
                    .map(|(key, prefix, _)| (key, format!("{prefix}<minted>")))
                    .collect();
                let out = substitute_secrets(&args, schema, &minted);
                assert_eq!(Value::Object(out), expected["args"], "{name}");
            }
            if let Some(expected) = case.get("redacted") {
                assert_eq!(
                    Value::Object(redact_args(&args, schema)),
                    *expected,
                    "{name}"
                );
            }
        }
    }

    fn entry(overrides: Value) -> Value {
        let mut entry = json!({
            "job_id": "j",
            "label": "Flow",
            "kind": "script",
            "depth": 1,
            "sibling_index": 1,
            "sibling_count": 1,
            "status": "success",
            "success": true,
            "result_prefix": "\"ok\"",
            "result_length": 4,
        });
        for (key, value) in overrides.as_object().unwrap() {
            entry[key] = value.clone();
        }
        entry
    }

    fn root() -> Value {
        entry(json!({ "kind": "flow", "depth": 0, "step_path": "" }))
    }

    fn shape(entries: Vec<Value>) -> Value {
        serde_json::from_str(&shape_flow_run_tree(
            &json!({ "entries": entries }),
            &Map::new(),
        ))
        .unwrap()
    }

    fn loop_entries(n: i64, failed: &[i64]) -> Vec<Value> {
        let mut entries = vec![root()];
        for i in 1..=n {
            entries.push(entry(json!({
                "step_path": "l", "flow_step_id": "l", "kind": "flow",
                "parent_module_type": "forloopflow", "sibling_index": i, "sibling_count": n,
                "status": if failed.contains(&i) { "failure" } else { "success" },
                "success": !failed.contains(&i),
            })));
        }
        entries
    }

    #[test]
    fn subflow_steps_nest_under_their_parent_step() {
        let rendered = shape(vec![
            root(),
            entry(json!({ "step_path": "a", "flow_step_id": "a" })),
            entry(json!({ "step_path": "b", "flow_step_id": "b", "kind": "flow" })),
            entry(json!({
                "step_path": "b/c", "flow_step_id": "c", "depth": 2, "status": "failure",
                "success": false, "result_prefix": "{\"error\":\"boom\"}", "result_length": 16,
            })),
        ]);
        assert_eq!(rendered["run"]["status"], "success");
        assert!(rendered["run"].get("step").is_none());
        let step_b = &rendered["steps"][1];
        assert_eq!(step_b["step"], "b");
        assert_eq!(step_b["steps"][0]["step"], "b/c");
        assert_eq!(step_b["steps"][0]["result"], "{\"error\":\"boom\"}");
        assert!(rendered["hint"].is_string());
    }

    #[test]
    fn loop_iterations_collapse_to_a_tally() {
        let looped = &shape(loop_entries(50, &[3, 7, 21, 30]))["steps"][0];
        assert_eq!(looped["type"], "forloopflow");
        assert_eq!(looped["iterations"], 50);
        assert_eq!(looped["ok"], 46);
        assert_eq!(looped["failed_iterations"], json!([3, 7, 21, 30]));
        let shown: Vec<&Value> = looped["iterations_shown"]
            .as_array()
            .unwrap()
            .iter()
            .map(|i| &i["iteration"])
            .collect();
        assert_eq!(shown, [&json!(3), &json!(7), &json!(21), &json!(50)]);
        assert_eq!(looped["iterations_elided"], 46);

        let mut entries = loop_entries(4, &[]);
        entries[2] = entry(json!({
            "step_path": "l", "flow_step_id": "l", "parent_module_type": "forloopflow",
            "sibling_index": 2, "sibling_count": 4, "status": "running",
            "success": null, "result_prefix": null, "result_length": null,
        }));
        entries[3]["status"] = json!("skipped");
        let looped = &shape(entries)["steps"][0];
        assert_eq!(looped["ok"], 2);
        assert_eq!(looped["unfinished"], 1);
        assert_eq!(looped["skipped"], 1);
        assert!(looped.get("failed_iterations").is_none());
    }

    #[test]
    fn retried_steps_are_attempts_of_one_step() {
        let mut entries = vec![root()];
        for i in 1..=3 {
            entries.push(entry(json!({
                "step_path": "a", "flow_step_id": "a", "label": format!("Step a (attempt {i}/3)"),
                "parent_module_type": "rawscript", "sibling_index": i, "sibling_count": 3,
                "status": if i < 3 { "failure" } else { "success" }, "success": i == 3,
            })));
        }
        let step = &shape(entries)["steps"][0];
        assert!(step.get("iterations").is_none());
        assert_eq!(step["attempts"], 3);
        assert_eq!(step["label"], "Step a (attempt 3/3)");
        assert_eq!(step["previous_attempts"][1]["status"], "failure");
    }

    #[test]
    fn result_heads_shrink_to_fit_and_run_payloads_do_not_count() {
        let mut entries = vec![root()];
        for i in 0..60 {
            entries.push(entry(json!({
                "step_path": format!("s{i}"), "flow_step_id": format!("s{i}"),
                "result_prefix": "x".repeat(700), "result_length": 5000,
            })));
        }
        let mut overrides = Map::new();
        overrides.insert("logs".into(), "y".repeat(12000).into());
        let rendered = shape_flow_run_tree(&json!({ "entries": entries }), &overrides);
        assert!(rendered.len() - 12000 <= TREE_TOTAL_BUDGET_CHARS + 100);
        let parsed: Value = serde_json::from_str(&rendered).unwrap();
        assert_eq!(parsed["run"]["logs"].as_str().unwrap().len(), 12000);
        let step = &parsed["steps"][0];
        assert!(step["result"].as_str().is_none_or(|r| r.len() <= 250));
        assert_eq!(step["result_total_chars"], 5000);
    }

    #[test]
    fn truncation_counts_utf16_units_without_splitting_a_character() {
        let text = format!("{}😀b", "a".repeat(3));
        assert_eq!(js_head(&text, 4), "aaa");
        assert_eq!(js_head(&text, 5), "aaa😀");
        assert_eq!(js_tail(&text, 2), "b");
        let long = "é".repeat(STEP_RESULT_MAX_CHARS + 5);
        assert!(cap(&long, true).starts_with("… (truncated: 12005 chars total)\né"));
        assert_eq!(cap("short", false), "short");
    }

    #[test]
    fn args_conform_to_the_schema_and_read_back_redacted() {
        let schema = json!({ "properties": {
            "name": { "type": "string" },
            "locked": { "type": "number", "disabled": true, "default": 1 },
            "creds": { "type": "object", "properties": { "token": { "type": "string", "password": true } } },
            "file": { "type": "string", "contentEncoding": "base64" },
        }});
        let proposed = json!({
            "name": "x", "locked": 2, "extra": true,
            "creds": { "token": "s3cret", "user": "u" }, "file": "A".repeat(4096),
        });
        let (mut args, undeclared) =
            drop_undeclared_args(proposed.as_object().unwrap().clone(), &schema);
        assert_eq!(undeclared, ["extra"]);
        assert_eq!(enforce_disabled_defaults(&mut args, &schema), ["locked"]);
        assert_eq!(args["locked"], 1);
        let redacted = redact_args(&args, &schema);
        assert_eq!(
            redacted["creds"],
            json!({ "token": "<hidden>", "user": "u" })
        );
        assert_eq!(redacted["file"], "<file: 3 KB>");
        args["creds"]["token"] = json!("$var:u/admin/secret_arg/abc");
        assert_eq!(
            redact_args(&args, &schema)["creds"]["token"],
            "$var:u/admin/secret_arg/abc"
        );
    }

    #[test]
    fn agent_step_form_opens_on_what_the_step_sets() {
        let value = json!({ "type": "aiagent", "input_transforms": {
            "provider": { "type": "static", "value": { "kind": "openai" } },
            "user_message": { "type": "javascript", "expr": "flow_input.q" },
            "max_iterations": { "type": "static", "value": 10 },
            "temperature": { "type": "static", "value": 0.2 },
            "memory_id": { "type": "static", "value": "stale" },
        }});
        let proposed = json!({ "user_message": "hi", "enabled_tools": null });
        let (keys, args) = agent_step_form(&value, proposed.as_object().unwrap());
        assert_eq!(
            keys,
            [
                "provider",
                "temperature",
                "user_message",
                "system_prompt",
                "memory_id",
                "enabled_tools"
            ]
        );
        assert_eq!(args["user_message"], "hi");
        assert_eq!(args["enabled_tools"], json!([]));
        let mut run_args = args.clone();
        run_args.insert("memory_id".into(), json!(""));
        let transforms = agent_test_transforms(value.get("input_transforms"), &run_args, &keys);
        assert_eq!(
            transforms["user_message"]["expr"],
            "flow_input.user_message"
        );
        assert_eq!(transforms["max_iterations"]["value"], 10);
        assert!(!transforms.contains_key("memory_id"));
    }

    #[test]
    fn run_card_shows_a_failure_message_and_a_running_flow_step() {
        let failed = json!({
            "type": "CompletedJob", "success": false, "duration_ms": 3600,
            "result": { "error": { "name": "Error", "message": "duplicate key" } },
        });
        let card = run_card("j", Some(&failed));
        assert_eq!(card["status"], "failure");
        assert_eq!(card["result"], "Error: duplicate key");

        let running = json!({
            "type": "QueuedJob", "running": true,
            "flow_status": { "step": 1, "modules": [{ "id": "a" }, { "id": "b" }] },
        });
        let card = run_card("j", Some(&running));
        assert_eq!(
            (card["step"].clone(), card["steps"].clone()),
            (json!(2), json!(2))
        );
        assert_eq!(card["step_id"], "b");

        // Not read yet: still running, by id alone.
        assert_eq!(run_card("j", None)["status"], "running");

        let image =
            json!({ "type": "CompletedJob", "success": true, "result": { "png": "iVBORw0KGgo" } });
        let card = run_card("j", Some(&image));
        assert_eq!(
            (&card["result_kind"], &card["result"]),
            (&json!("file"), &json!("PNG image"))
        );
        assert_eq!(
            card["image"],
            json!({ "type": "png", "data": "iVBORw0KGgo" })
        );
        // Not base64: never put in a data URL.
        let odd = json!({ "type": "CompletedJob", "success": true, "result": { "png": "a\"b" } });
        assert!(run_card("j", Some(&odd)).get("image").is_none());

        // Cut by UTF-16 units: 800 emoji are 1,600 of them, past the head's 1,500.
        let emoji = json!({ "type": "CompletedJob", "success": true, "result": "😀".repeat(800) });
        assert_eq!(run_card("j", Some(&emoji))["result_cut"], true);
    }

    #[test]
    fn agent_card_names_tool_calls_and_says_what_waits() {
        let job = json!({
            "raw_flow": { "modules": [{ "id": crate::agent_runs::AGENT_NODE_ID }] },
            "flow_status": { "modules": [{
                "id": crate::agent_runs::AGENT_NODE_ID,
                "agent_actions": [
                    { "type": "tool_call", "job_id": "j1", "function_name": "lookup_order", "module_id": "t" },
                    { "type": "question", "call_id": "c", "question": "Which region?", "expires_at": "x" }
                ],
                "agent_actions_success": [true]
            }] }
        });
        let mut steps = vec![json!({
            "step": crate::agent_runs::AGENT_NODE_ID,
            "steps": [{ "step": "x/", "job_id": "j1" }]
        })];
        let card = agent_card(&job, &mut steps);
        assert_eq!(card["agent_run"], true);
        assert_eq!(card["waiting"]["question"], "Which region?");
        // A saved agent's one internal step gives way to its tool calls, named.
        assert_eq!(steps.len(), 1);
        assert_eq!(steps[0]["tool"], "lookup_order");
        // A run that ended no longer waits, answered or not.
        let mut ended = job.clone();
        ended["success"] = json!(false);
        assert!(agent_card(&ended, &mut vec![]).get("waiting").is_none());
        // An answered request no longer waits.
        let mut answered = job.clone();
        answered["flow_status"]["modules"][0]["agent_actions_success"] = json!([true, true]);
        assert!(agent_card(&answered, &mut vec![]).get("waiting").is_none());
        // The agent's answer, out of its envelope.
        assert!(is_agent_envelope(
            &json!({ "output": "hi", "messages": [] })
        ));
        assert!(!is_agent_envelope(
            &json!({ "output": "hi", "messages": [], "extra": 1 })
        ));
    }

    #[test]
    fn jsonb_text_len_matches_postgres_printing() {
        // As `select '{"png": {"content": "iVBO", "filename": "a.png"}}'::jsonb::text`.
        let wrapped = json!({ "png": { "content": "iVBO", "filename": "a.png" } });
        let printed = r#"{"png": {"content": "iVBO", "filename": "a.png"}}"#;
        assert_eq!(jsonb_text_len(&wrapped), printed.chars().count() as u64);
        assert_eq!(
            jsonb_text_len(&json!([1, "a\"b"])),
            r#"[1, "a\"b"]"#.len() as u64
        );
    }

    #[test]
    fn image_results_are_the_shapes_the_run_page_draws() {
        let inline = |kind, data| vec![ImageRef::Inline { kind, data }];
        let s3 = |key, storage| ImageRef::S3 { key, storage };
        assert_eq!(
            image_refs(&json!({ "png": "iVBORw0KGgo=" })),
            inline("png", "iVBORw0KGgo=")
        );
        assert_eq!(
            image_refs(&json!({ "jpeg": { "content": "/9j/4A==" } })),
            inline("jpeg", "/9j/4A==")
        );
        assert_eq!(
            image_refs(&json!({ "s3": "charts/q3.PNG" })),
            vec![s3("charts/q3.PNG", None)]
        );
        assert_eq!(
            image_refs(&json!("s3://secondary/a.webp")),
            vec![s3("a.webp", Some("secondary"))]
        );
        // A list counts when every item is a file, and only its images are read.
        let files = json!([{ "s3": "a.png", "storage": "secondary" }, { "s3": "b.csv" }, { "s3": "c.jpg" }]);
        assert_eq!(
            image_refs(&files),
            vec![s3("a.png", Some("secondary")), s3("c.jpg", None)]
        );
        for not_an_image in [
            json!([{ "s3": "a.png" }, { "rows": 1 }]),
            json!({ "svg": "<svg/>" }),
            json!({ "chart": { "png": "iVBORw0KGgo=" } }),
            json!({ "png": "iVBORw0KGgo=", "rows": 1 }),
            json!({ "png": "not base64!" }),
            json!({ "s3": "report.pdf" }),
        ] {
            assert!(image_refs(&not_an_image).is_empty(), "{not_an_image}");
        }
    }

    #[test]
    fn a_result_is_downloadable_in_the_shapes_the_run_page_offers() {
        let s3 = |key, storage| ResultFile::S3 { key, storage, disabled: false };
        let inline = |kind, data, name| ResultFile::Inline { kind, data, name };
        assert_eq!(
            result_files(&json!({ "s3": "out/report.pdf" })),
            vec![s3("out/report.pdf", None)]
        );
        assert_eq!(
            result_files(&json!([{ "s3": "a.csv" }, { "s3": "b.png", "storage": "x" }])),
            vec![s3("a.csv", None), s3("b.png", Some("x"))]
        );
        let hidden = json!({ "s3": "a.csv", "disable_download": true });
        assert!(!result_files(&hidden)[0].downloadable());
        assert_eq!(
            result_files(&json!({ "file": "aGk=", "filename": "notes.txt" })),
            vec![inline("file", "aGk=", Some("notes.txt"))]
        );
        assert_eq!(
            result_files(&json!({ "file": { "content": "aGk=", "filename": "a.txt" } })),
            vec![inline("file", "aGk=", Some("a.txt"))]
        );
        assert_eq!(
            result_files(&json!({ "pdf": "JVBERi0=" })),
            vec![inline("pdf", "JVBERi0=", None)]
        );
        assert_eq!(
            result_files(&json!({ "svg": "<svg/>" })),
            vec![inline("svg", "<svg/>", None)]
        );
        for no_file in [
            json!("s3://bucket/a.csv"),
            json!([{ "s3": "a.csv" }, 1]),
            json!({ "html": "<p/>" }),
            json!({ "png": "not base64!" }),
            json!({ "rows": 1 }),
        ] {
            assert!(result_files(&no_file).is_empty(), "{no_file}");
        }
    }

    /// A file result past the job read's cut reaches the card as a stand-in: it must be named
    /// and offered to download as the result itself would be.
    #[test]
    fn a_big_file_stands_in_as_the_card_names_and_downloads_it() {
        for (keys, nested, name, label, file_name) in [
            (&["pdf"][..], false, None, "PDF document", None),
            (&["file"], false, None, "File", None),
            (&["file"], true, None, "File", None),
            (
                &["file", "filename"],
                false,
                Some("b.bin"),
                "File b.bin",
                Some("b.bin"),
            ),
        ] {
            let stand_in = file_stand_in(keys, nested, name).unwrap();
            assert_eq!(
                describe_result(&stand_in).as_deref(),
                Some(label),
                "{stand_in}"
            );
            let files = result_files(&stand_in);
            let [ResultFile::Inline { name, .. }] = &files[..] else {
                panic!("{stand_in}: {files:?}");
            };
            assert_eq!(*name, file_name, "{stand_in}");
            assert!(card_image(&stand_in).is_none(), "{stand_in}");
        }
        assert!(file_stand_in(&["file", "filename", "x"], false, Some("c")).is_none());
        assert!(file_stand_in(&["file", "filename"], false, None).is_none());
    }

    #[test]
    fn an_attached_inline_image_reads_as_its_label() {
        let job =
            json!({ "type": "CompletedJob", "success": true, "result": { "png": "iVBORw0KGgo=" } });
        let note = ImageNote {
            key: "result_image",
            text: "attached".into(),
            label: Some("PNG image".into()),
        };
        let text = shape_run(
            "j",
            &job,
            Ok(String::new()),
            &json!({ "entries": [] }),
            Some(&note),
        );
        assert!(
            text.contains(r#""result": "PNG image""#)
                && text.contains(r#""result_image": "attached""#),
            "{text}"
        );
        assert!(!text.contains("iVBORw0KGgo"), "{text}");
    }

    #[test]
    fn steps_are_named_from_the_flow_at_any_depth() {
        let flow = json!({ "modules": [{
            "id": "loop", "summary": "Each customer",
            "value": { "type": "forloopflow", "parallel": true, "modules": [
                { "id": "inner", "value": { "type": "rawscript", "language": "python3" } }
            ] }
        }] });
        let mut steps = vec![json!({
            "step": "loop", "iterations": 1,
            "iterations_shown": [{ "step": "loop", "iteration": 1, "steps": [{ "step": "loop/inner" }] }]
        })];
        let mut modules = HashMap::new();
        collect_modules(&flow, &mut modules);
        name_steps(&mut steps, &modules);
        assert_eq!(steps[0]["summary"], "Each customer");
        assert_eq!(steps[0]["module"]["parallel"], true);
        // An iteration is named by its place, its steps by their module.
        assert!(steps[0]["iterations_shown"][0].get("module").is_none());
        assert!(steps[0].get("branches").is_none());
        let inner = &steps[0]["iterations_shown"][0]["steps"][0];
        assert_eq!(inner["module"]["language"], "python3");
    }
}
