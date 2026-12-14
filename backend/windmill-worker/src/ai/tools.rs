use crate::ai::pause::{start_approval, start_question, PendingPause};
use crate::ai::stream_event_processor::StreamEventProcessor;
use crate::ai::utils::{
    add_message_to_conversation, execute_mcp_tool, get_step_name_from_flow,
    set_flow_status_module_action_success_at, update_flow_status_module_with_actions,
    update_flow_status_module_with_actions_success, FlowContext,
};
use crate::common::{get_root_job_id, OccupancyMetrics};
use crate::result_processor::handle_non_flow_job_error;
use crate::worker::{create_span_with_name, log_context_for_job, record_job_span_status};
use crate::worker_flow::{
    check_built_reference, evaluate_input_transform, raw_script_to_payload, resolve_flow_step_tag,
    script_to_payload, JobPayloadWithTag,
};
use crate::{create_job_dir, handle_queued_job, JobCompletedSender};
use anyhow::Context;
use mappable_rc::Marc;
use serde::{Deserialize, Serialize};
use serde_json::value::RawValue;
use sqlx::types::Json;
use std::{
    collections::HashMap,
    sync::Arc,
    time::{Duration, Instant},
};
use tracing::Instrument;
use uuid::Uuid;
use windmill_ai::{ai_types::OpenAIToolCall, query_builder::StreamEventSink, types::*};
use windmill_common::flows::InputTransform;
use windmill_common::jobs::JobPayload;
use windmill_common::variables::{untrusted_arg_interpolates, ReferenceSources};

#[cfg(feature = "mcp")]
use windmill_mcp::McpClient;

#[cfg(not(feature = "mcp"))]
pub struct McpClientStub;

#[cfg(not(feature = "mcp"))]
type McpClient = McpClientStub;
use windmill_common::{
    client::AuthedClient,
    db::DB,
    error::Error,
    flow_conversations::{MessageExtras, MessageType},
    flow_status::AgentAction,
    flows::FlowModuleValue,
    worker::{make_tool_job_pull_query, to_raw_value, Connection, WORKER_CONFIG},
};
use windmill_queue::{
    append_logs, check_tag_available_for_push, get_mini_pulled_job, pull, push, resolve_push_tag,
    tag_reads_flow_expr, try_admit_owned_job, MiniCompletedJob, MiniPulledJob, PushArgs,
    PushIsolationLevel,
};

/// Shared collection of abort handles for spawned tool tasks.
/// Used to abort in-flight tasks when the parent agent is force-cancelled.
pub type ToolAbortHandles = Arc<std::sync::Mutex<Vec<tokio::task::AbortHandle>>>;

/// Context for tool execution containing all required references and state
pub struct ToolExecutionContext<'a> {
    // Database & connections
    pub db: &'a DB,
    pub conn: &'a Connection,

    // Job context
    pub job: &'a MiniPulledJob,
    pub parent_job: Option<&'a Uuid>,
    pub summary: &'a Option<&'a str>,
    pub flow_step_id_override: Option<&'a str>,

    // Execution parameters
    pub client: &'a AuthedClient,
    pub worker_dir: &'a str,
    pub base_internal_url: &'a str,
    pub worker_name: &'a str,
    pub hostname: &'a str,

    // Runtime state
    pub occupancy_metrics: &'a mut OccupancyMetrics,
    pub killpill_rx: &'a mut tokio::sync::broadcast::Receiver<()>,

    // Optional streaming & chat
    pub stream_event_processor: Option<&'a StreamEventProcessor>,
    pub flow_context: &'a mut FlowContext,
    pub omit_output_from_conversation: bool,
    /// The agent's flow `preserve_step_tags`: its tools pick their tag as that flow's steps do.
    pub preserve_step_tags: bool,
    /// The thinking that led to this round's calls, stored on the first tool row written.
    /// None when the round wrote text, whose row carries it.
    pub reasoning: Option<String>,
    pub previous_result: &'a Option<Box<RawValue>>,
    pub id_context: &'a Option<crate::js_eval::IdContext>,

    // Abort handles for spawned tool tasks (used for force-cancel cleanup)
    pub tool_abort_handles: ToolAbortHandles,
    pub job_completed_tx: JobCompletedSender,
}

/// Execute all tool calls from an AI response
pub async fn execute_tool_calls(
    mut ctx: ToolExecutionContext<'_>,
    tool_calls: &[OpenAIToolCall],
    tools: &[Tool],
    mcp_clients: &HashMap<String, Arc<McpClient>>,
    actions: &mut Vec<AgentAction>,
    final_events_str: &mut String,
    structured_output_tool_name: &Option<String>,
    gate: ApprovalGate<'_>,
) -> Result<ToolCallsOutcome, Error> {
    let mut messages = Vec::new();
    let mut used_structured_output_tool = false;
    let mut final_content = None;

    let CallPlan { to_run, refusals, deferred, pause } = plan_calls(
        tool_calls,
        tools,
        &gate,
        structured_output_tool_name.as_deref(),
    );

    // Answered calls were streamed as running when the agent parked.
    let announced = matches!(gate, ApprovalGate::Ask);
    for call in deferred.iter().chain(refusals.iter().map(|(call, _)| call)) {
        if let Some(stream_event_processor) = ctx.stream_event_processor.filter(|_| announced) {
            let event = StreamingEvent::ToolExecution {
                call_id: call.id.clone(),
                function_name: call.function.name.clone(),
            };
            stream_event_processor.send(event, final_events_str).await?;
        }
    }
    for (call, refusal) in refusals {
        refuse_tool_call(&mut ctx, call, &refusal, &mut messages, final_events_str).await?;
    }

    let mut started = Vec::new();
    let mut calls = to_run.into_iter().peekable();
    while let Some(tool_call) = calls.next() {
        // Stream tool call progress
        if let Some(stream_event_processor) = ctx.stream_event_processor {
            let event = StreamingEvent::ToolExecution {
                call_id: tool_call.id.clone(),
                function_name: tool_call.function.name.clone(),
            };
            stream_event_processor.send(event, final_events_str).await?;
        }

        // Check if this is the structured output tool
        if structured_output_tool_name
            .as_ref()
            .map_or(false, |name| tool_call.function.name == *name)
        {
            used_structured_output_tool = true;
            messages.push(OpenAIMessage {
                role: "tool".to_string(),
                content: Some(OpenAIContent::Text(
                    "Successfully ran structured_output tool".to_string(),
                )),
                tool_call_id: Some(tool_call.id.clone()),
                ..Default::default()
            });
            // The answer ends the turn, but the history can be sent again after a background
            // result, and a provider refuses a call left unanswered.
            for skipped in calls.by_ref() {
                messages.push(OpenAIMessage {
                    role: "tool".to_string(),
                    content: Some(OpenAIContent::Text(
                        "Not run: the structured answer ended this turn.".to_string(),
                    )),
                    tool_call_id: Some(skipped.id.clone()),
                    ..Default::default()
                });
            }
            // An action like a text answer's: the run page matches tagged messages to actions by
            // position, and with background tools a run can go on after this answer.
            actions.push(AgentAction::Message {});
            if let Some(parent_job) = ctx.parent_job {
                update_flow_status_module_with_actions(ctx.db, parent_job, actions).await?;
                update_flow_status_module_with_actions_success(ctx.db, parent_job, true).await?;
            }
            messages.push(OpenAIMessage {
                role: "assistant".to_string(),
                content: Some(OpenAIContent::Text(tool_call.function.arguments.clone())),
                agent_action: Some(AgentAction::Message {}),
                ..Default::default()
            });
            final_content = Some(OpenAIContent::Text(tool_call.function.arguments.clone()));
            break;
        }

        let tool = tools
            .iter()
            .find(|t| t.def.function.name == tool_call.function.name);

        if let Some(tool) = tool {
            if let Some(mcp_source) = &tool.mcp_source {
                execute_mcp_tool_call(
                    &mut ctx,
                    tool_call,
                    mcp_clients,
                    mcp_source,
                    actions,
                    &mut messages,
                    final_events_str,
                )
                .await?;
            } else if tool.module.is_some() && interpolating_args(tool_call) {
                let error_msg = "Tool call refused: its arguments could not be read, or reference \
                                 variables, resources or reserved names ($var:, $jsonvar:, \
                                 $res:, $encrypted:, $WM_)";
                refuse_tool_call(
                    &mut ctx,
                    tool_call,
                    error_msg,
                    &mut messages,
                    final_events_str,
                )
                .await?;
            } else if tool.module.is_some() && tool.background_after_secs == Some(0) {
                started.push(
                    start_background_tool(&mut ctx, tool_call, tool, actions, &mut messages)
                        .await?,
                );
            } else if tool.module.is_some() {
                let mut batch = vec![(tool_call, tool)];
                while let Some(next_call) = calls.peek() {
                    if structured_output_tool_name.as_deref()
                        == Some(next_call.function.name.as_str())
                    {
                        break;
                    }
                    let Some(next_tool) = tools.iter().find(|t| {
                        t.def.function.name == next_call.function.name
                            && t.mcp_source.is_none()
                            && t.module.is_some()
                            && t.background_after_secs != Some(0)
                    }) else {
                        break;
                    };
                    if interpolating_args(next_call) {
                        break;
                    }
                    batch.push((calls.next().unwrap(), next_tool));
                }
                execute_windmill_tools(
                    &mut ctx,
                    &batch,
                    actions,
                    &mut messages,
                    &mut started,
                    final_events_str,
                )
                .await?;
            } else {
                return Err(Error::internal_err(format!(
                    "Tool type not supported: {}",
                    tool_call.function.name
                )));
            }
        } else {
            return Err(Error::internal_err(format!(
                "Tool not found: {}",
                tool_call.function.name
            )));
        }
    }

    Ok(ToolCallsOutcome { messages, final_content, used_structured_output_tool, pause, started })
}

/// A turn's calls: run now, refused with a message, or held for a person's answer.
struct CallPlan<'a> {
    to_run: Vec<&'a OpenAIToolCall>,
    refusals: Vec<(&'a OpenAIToolCall, String)>,
    deferred: Vec<&'a OpenAIToolCall>,
    pause: Option<PendingPause>,
}

fn plan_calls<'a>(
    tool_calls: &'a [OpenAIToolCall],
    tools: &[Tool],
    gate: &ApprovalGate<'_>,
    structured_output_tool_name: Option<&str>,
) -> CallPlan<'a> {
    let tool_of = |call: &OpenAIToolCall| {
        tools
            .iter()
            .find(|t| t.def.function.name == call.function.name)
    };
    let mut plan = CallPlan { to_run: vec![], refusals: vec![], deferred: vec![], pause: None };
    match gate {
        ApprovalGate::Answered(Some(refusal)) => plan
            .refusals
            .extend(tool_calls.iter().map(|call| (call, refusal.to_string()))),
        ApprovalGate::Answered(None) => {
            for call in tool_calls {
                match tool_of(call) {
                    Some(_) => plan.to_run.push(call),
                    None => plan
                        .refusals
                        .push((call, "Not run: this tool is no longer available.".into())),
                }
            }
        }
        // Calls that need a person wait for the answer; every other call runs now.
        ApprovalGate::Ask => {
            // A call the run would refuse anyway is refused now rather than shown to the approver.
            let held = |call: &OpenAIToolCall| {
                tool_of(call).is_some_and(|t| {
                    t.requires_approval && !(t.module.is_some() && interpolating_args(call))
                })
            };
            let approval_calls: Vec<_> = tool_calls.iter().filter(|call| held(call)).collect();
            for call in tool_calls {
                match tool_of(call) {
                    _ if held(call) => {}
                    Some(Tool { question_timeout_secs: Some(timeout_secs), .. }) => {
                        let refusal = if !approval_calls.is_empty() {
                            "Not run: ask it again once the pending approval is answered."
                        } else if plan.pause.is_some() {
                            "Not run: ask one question at a time."
                        } else {
                            match start_question(*timeout_secs, call) {
                                Ok(question) => {
                                    plan.pause = Some(question);
                                    plan.deferred.push(call);
                                    continue;
                                }
                                Err(e) => {
                                    plan.refusals.push((call, e));
                                    continue;
                                }
                            }
                        };
                        plan.refusals.push((call, refusal.to_string()));
                    }
                    _ => plan.to_run.push(call),
                }
            }
            if !approval_calls.is_empty() {
                plan.deferred.extend(approval_calls.iter().copied());
                plan.pause = Some(start_approval(approval_calls));
            }
            // The structured answer ends the run, so it cannot come before the answer it waits on.
            if plan.pause.is_some() {
                if let Some(at) = plan
                    .to_run
                    .iter()
                    .position(|c| Some(c.function.name.as_str()) == structured_output_tool_name)
                {
                    plan.refusals.push((
                        plan.to_run.remove(at),
                        "Not run: give your answer once the pending request is answered.".into(),
                    ));
                }
            }
        }
    }
    plan
}

pub struct ToolCallsOutcome {
    pub messages: Vec<OpenAIMessage>,
    pub final_content: Option<OpenAIContent>,
    pub used_structured_output_tool: bool,
    /// The turn asked a person something: the agent parks, those calls unanswered.
    pub pause: Option<PendingPause>,
    /// Background tool calls this turn started.
    pub started: Vec<BackgroundJob>,
}

/// A background tool call, answered when its job started and still owed its result.
#[derive(Serialize, Deserialize, Clone, Debug)]
pub(crate) struct BackgroundJob {
    pub call_id: String,
    pub function_name: String,
    pub arguments: String,
    pub module_id: String,
    pub job_id: Uuid,
    /// Its position in the run's actions, which is where its outcome is recorded.
    pub action_index: usize,
    /// A nested agent's result is an envelope; the model gets its `output`.
    pub is_agent: bool,
    /// Started by an earlier turn this run took over: `action_index` is that turn's, so this run
    /// records no outcome for it.
    #[serde(default)]
    pub adopted: bool,
}

/// A background job that finished: whether it succeeded, and what the model is told it returned.
pub(crate) struct FinishedBackgroundJob {
    pub job: BackgroundJob,
    pub success: bool,
    pub content: String,
}

impl FinishedBackgroundJob {
    /// What the model reads. Its call was answered when the job started, so the result comes as a
    /// message of its own, tagged with the call's action for the run's trace.
    pub fn message(&self) -> OpenAIMessage {
        let job = &self.job;
        let outcome = if self.success { "finished" } else { "failed" };
        OpenAIMessage {
            role: "user".to_string(),
            content: Some(OpenAIContent::Text(format!(
                "Background tool `{}` (call {}, job {}) {outcome}. Result:\n{}",
                job.function_name, job.call_id, job.job_id, self.content
            ))),
            agent_action: Some(AgentAction::ToolCall {
                job_id: job.job_id,
                function_name: job.function_name.clone(),
                module_id: job.module_id.clone(),
            }),
            ..Default::default()
        }
    }

    /// The chat transcript row, shaped like a foreground tool's.
    pub fn chat_row(&self) -> (String, MessageExtras) {
        let job = &self.job;
        let content = if self.success {
            format!("Used {} tool", job.function_name)
        } else {
            format!("Error executing {}", job.function_name)
        };
        let extras = MessageExtras {
            tool_arguments: Some(job.arguments.clone()),
            tool_result: Some(self.content.clone()),
            ..Default::default()
        };
        (content, extras)
    }
}

/// Take the background jobs that have finished out of `running`.
pub(crate) async fn take_finished_background_jobs(
    db: &DB,
    workspace_id: &str,
    running: &mut Vec<BackgroundJob>,
) -> Result<Vec<FinishedBackgroundJob>, Error> {
    let ids: Vec<Uuid> = running.iter().map(|b| b.job_id).collect();
    let completed = sqlx::query!(
        "SELECT id, status = 'success' AS \"success!\", result AS \"result: Json<Box<RawValue>>\"
                FROM v2_job_completed WHERE workspace_id = $1 AND id = ANY($2)",
        workspace_id,
        &ids,
    )
    .fetch_all(db)
    .await?;
    let mut finished = Vec::with_capacity(completed.len());
    for (id, success, result) in completed.into_iter().map(|c| (c.id, c.success, c.result)) {
        let Some(index) = running.iter().position(|b| b.job_id == id) else {
            continue;
        };
        let job = running.remove(index);
        let result = result
            .map(|r| r.0)
            .unwrap_or_else(|| to_raw_value(&serde_json::Value::Null));
        let content = if job.is_agent && success {
            extract_ai_agent_output(&result).unwrap_or_else(|| result.get().to_string())
        } else {
            result.get().to_string()
        };
        finished.push(FinishedBackgroundJob { job, success, content });
    }
    // Call order, so a run reads the same however the completions raced.
    finished.sort_by_key(|f| f.job.action_index);
    Ok(finished)
}

async fn start_background_tool(
    ctx: &mut ToolExecutionContext<'_>,
    tool_call: &OpenAIToolCall,
    tool: &Tool,
    actions: &mut Vec<AgentAction>,
    messages: &mut Vec<OpenAIMessage>,
) -> Result<BackgroundJob, Error> {
    let job_id = ulid::Ulid::new().into();
    // Never reserved for this worker: it is busy with the agent, which may park before the job
    // is pulled.
    enqueue_windmill_tool(ctx, tool_call, tool, actions, job_id, false).await?;
    let action_index = actions.len() - 1;
    let content = format!(
        "Started in the background as job {job_id}. Its result arrives in a later message: keep \
         working meanwhile, or finish your answer and you will continue once it is in."
    );
    let row = format!("Started {} in the background", tool_call.function.name);
    answer_in_background(
        ctx,
        tool_call,
        tool,
        actions,
        messages,
        job_id,
        action_index,
        content,
        row,
    )
    .await
}

/// Answer a call whose job keeps running, and hand the job to the agent's background list.
async fn answer_in_background(
    ctx: &mut ToolExecutionContext<'_>,
    tool_call: &OpenAIToolCall,
    tool: &Tool,
    actions: &[AgentAction],
    messages: &mut Vec<OpenAIMessage>,
    job_id: Uuid,
    action_index: usize,
    content: String,
    row: String,
) -> Result<BackgroundJob, Error> {
    if let Some(parent_job) = ctx.parent_job {
        set_flow_status_module_action_success_at(ctx.db, parent_job, action_index, None).await?;
    }
    messages.push(OpenAIMessage {
        role: "tool".to_string(),
        content: Some(OpenAIContent::Text(content.clone())),
        tool_call_id: Some(tool_call.id.clone()),
        agent_action: actions.get(action_index).cloned(),
        ..Default::default()
    });
    let extras = MessageExtras {
        tool_arguments: Some(tool_call.function.arguments.clone()),
        tool_result: Some(content),
        ..Default::default()
    };
    add_tool_message_to_chat(ctx, Some(job_id), &row, true, Some(extras)).await;
    Ok(BackgroundJob {
        call_id: tool_call.id.clone(),
        function_name: tool_call.function.name.clone(),
        arguments: tool_call.function.arguments.clone(),
        module_id: tool
            .module
            .as_ref()
            .map(|m| m.id.clone())
            .unwrap_or_default(),
        job_id,
        action_index,
        is_agent: tool.module.as_ref().is_some_and(|module| {
            matches!(
                module.get_value(),
                Ok(FlowModuleValue::AIAgent { .. } | FlowModuleValue::AIDecision { .. })
            )
        }),
        adopted: false,
    })
}

pub enum ApprovalGate<'a> {
    /// Park on calls of tools that require approval, and on a question.
    Ask,
    /// A person answered an approval request for these calls: run them, or refuse each with
    /// this message.
    Answered(Option<&'a str>),
}

/// Whether the model wrote an argument the tool's job would interpolate with the agent's token,
/// which may be an identity it runs on behalf of. Only the step's own input transforms may name
/// variables and resources; the model's arguments are text from whoever talks to it.
fn interpolating_args(tool_call: &OpenAIToolCall) -> bool {
    // Empty for a tool called without arguments, which runs as `{}`.
    let args = &tool_call.function.arguments;
    !args.is_empty() && untrusted_arg_interpolates(args)
}

async fn refuse_tool_call(
    ctx: &mut ToolExecutionContext<'_>,
    tool_call: &OpenAIToolCall,
    error_msg: &str,
    messages: &mut Vec<OpenAIMessage>,
    final_events_str: &mut String,
) -> Result<(), Error> {
    messages.push(OpenAIMessage {
        role: "tool".to_string(),
        content: Some(OpenAIContent::Text(error_msg.to_string())),
        tool_call_id: Some(tool_call.id.clone()),
        ..Default::default()
    });
    if let Some(stream_event_processor) = ctx.stream_event_processor {
        let event = StreamingEvent::ToolResult {
            call_id: tool_call.id.clone(),
            function_name: tool_call.function.name.clone(),
            result: error_msg.to_string(),
            success: false,
        };
        stream_event_processor.send(event, final_events_str).await?;
    }
    let (content, extras) = windmill_tool_row(tool_call, false, error_msg);
    let agent_job_id = ctx.job.id;
    add_tool_message_to_chat(ctx, Some(agent_job_id), &content, false, Some(extras)).await;
    Ok(())
}

/// Execute an MCP tool call
async fn execute_mcp_tool_call(
    ctx: &mut ToolExecutionContext<'_>,
    tool_call: &OpenAIToolCall,
    mcp_clients: &HashMap<String, Arc<McpClient>>,
    mcp_source: &McpToolSource,
    actions: &mut Vec<AgentAction>,
    messages: &mut Vec<OpenAIMessage>,
    final_events_str: &mut String,
) -> Result<(), Error> {
    let tool_result =
        execute_mcp_tool(mcp_clients, mcp_source, &tool_call.function.arguments).await;

    let call_id = ulid::Ulid::new().into();
    let resource_path = &mcp_source.resource_path;
    let tool_name = &tool_call.function.name;
    let arguments = serde_json::from_str(&tool_call.function.arguments).ok();

    actions.push(AgentAction::McpToolCall {
        call_id,
        function_name: tool_name.clone(),
        resource_path: resource_path.clone(),
        arguments: arguments.clone(),
    });

    if let Some(parent_job) = ctx.parent_job {
        update_flow_status_module_with_actions(ctx.db, parent_job, actions).await?;
    }

    match tool_result {
        Ok(result) => {
            let result_str =
                serde_json::to_string_pretty(&result).unwrap_or_else(|_| result.to_string());

            messages.push(OpenAIMessage {
                role: "tool".to_string(),
                content: Some(OpenAIContent::Text(result_str.clone())),
                tool_call_id: Some(tool_call.id.clone()),
                agent_action: Some(AgentAction::McpToolCall {
                    call_id,
                    function_name: tool_name.clone(),
                    resource_path: resource_path.clone(),
                    arguments: arguments.clone(),
                }),
                ..Default::default()
            });

            // Stream tool result
            if let Some(stream_event_processor) = ctx.stream_event_processor {
                let event = StreamingEvent::ToolResult {
                    call_id: tool_call.id.clone(),
                    function_name: tool_call.function.name.clone(),
                    result: result.to_string(),
                    success: true,
                };
                stream_event_processor.send(event, final_events_str).await?;
            }

            if let Some(parent_job) = ctx.parent_job {
                update_flow_status_module_with_actions_success(ctx.db, parent_job, true).await?;
            }

            // An MCP tool runs inside the agent's job, whose result holds every call of the
            // turn and nothing tying one of them to this row: same job id for all of them,
            // no call id on the row. Kept here so the card shows this call — and the row
            // names that job, so retention sweeps it with every other row of the turn.
            let content = format!("Used {} tool", tool_call.function.name);
            let agent_job_id = ctx.job.id;
            add_tool_message_to_chat(
                ctx,
                Some(agent_job_id),
                &content,
                true,
                Some(MessageExtras {
                    tool_arguments: Some(tool_call.function.arguments.clone()),
                    tool_result: Some(result_str),
                    ..Default::default()
                }),
            )
            .await;
        }
        Err(e) => {
            let error_msg = format!("MCP tool error: {}", e);
            tracing::error!("{}", error_msg);

            messages.push(OpenAIMessage {
                role: "tool".to_string(),
                content: Some(OpenAIContent::Text(error_msg.clone())),
                tool_call_id: Some(tool_call.id.clone()),
                agent_action: Some(AgentAction::McpToolCall {
                    call_id,
                    function_name: tool_name.clone(),
                    resource_path: resource_path.clone(),
                    arguments: arguments.clone(),
                }),
                ..Default::default()
            });

            // Stream tool error
            if let Some(stream_event_processor) = ctx.stream_event_processor {
                let event = StreamingEvent::ToolResult {
                    call_id: tool_call.id.clone(),
                    function_name: tool_name.clone(),
                    result: error_msg.clone(),
                    success: false,
                };
                stream_event_processor.send(event, final_events_str).await?;
            }

            if let Some(parent_job) = ctx.parent_job {
                update_flow_status_module_with_actions_success(ctx.db, parent_job, false).await?;
            }

            // Add tool message to conversation if chat_input_enabled. The row is worded from
            // the tool, like every other tool row, and the error it failed with is its result
            // — the one field a call that produced nothing else still has something to put in.
            let agent_job_id = ctx.job.id;
            let content = format!("Error executing {}", tool_name);
            add_tool_message_to_chat(
                ctx,
                Some(agent_job_id),
                &content,
                false,
                Some(MessageExtras {
                    tool_arguments: Some(tool_call.function.arguments.clone()),
                    tool_result: Some(error_msg.clone()),
                    ..Default::default()
                }),
            )
            .await;
        }
    }

    Ok(())
}

/// The model's arguments, keeping only the inputs the tool was advertised with. Control
/// arguments (`_ENTRYPOINT_OVERRIDE`, `_TEMP_SCRIPT_REFS`) and a sub-agent's settings
/// (`memory`) come from the flow definition, never from the model's call.
fn model_tool_call_args(
    tool_call: &OpenAIToolCall,
    tool: &Tool,
) -> Result<HashMap<String, Box<RawValue>>, Error> {
    let raw_tool_call_args = if tool_call.function.arguments.is_empty() {
        "{}"
    } else {
        tool_call.function.arguments.as_str()
    };

    let mut tool_call_args = serde_json::from_str::<HashMap<String, Box<RawValue>>>(
        raw_tool_call_args,
    )
    .with_context(|| {
        format!(
            "Failed to parse tool call arguments for tool call {}: {}",
            tool_call.function.name, tool_call.function.arguments
        )
    })?;

    let schema = serde_json::from_str::<serde_json::Value>(tool.def.function.parameters.get())
        .context("Failed to parse tool schema")?;
    let offered = schema.get("properties").and_then(|p| p.as_object());
    tool_call_args.retain(|key, _| offered.is_some_and(|p| p.contains_key(key)));
    Ok(tool_call_args)
}

/// Execute a Windmill tool (script or flow)
async fn enqueue_windmill_tool(
    ctx: &ToolExecutionContext<'_>,
    tool_call: &OpenAIToolCall,
    tool: &Tool,
    actions: &mut Vec<AgentAction>,
    job_id: Uuid,
    reserved: bool,
) -> Result<(Uuid, bool), Error> {
    // Regular Windmill tools must have a module
    let tool_module = tool.module.as_ref().ok_or_else(|| {
        Error::internal_err(format!("Tool {} has no module", tool_call.function.name))
    })?;

    actions.push(AgentAction::ToolCall {
        job_id,
        function_name: tool_call.function.name.clone(),
        module_id: tool_module.id.clone(),
    });

    if let Some(parent_job) = ctx.parent_job {
        update_flow_status_module_with_actions(ctx.db, parent_job, actions).await?;
    }

    let mut tool_call_args = model_tool_call_args(tool_call, tool)?;

    let tool_value = tool_module.get_value()?;

    // Get input transforms given by the user and merge them with AI given args
    let input_transforms = match &tool_value {
        FlowModuleValue::Script { input_transforms, .. }
        | FlowModuleValue::RawScript { input_transforms, .. }
        | FlowModuleValue::FlowScript { input_transforms, .. }
        | FlowModuleValue::AIAgent { input_transforms, .. }
        | FlowModuleValue::AIDecision { input_transforms, .. } => input_transforms,
        _ => {
            return Err(Error::internal_err(format!(
                "Unsupported tool: {}",
                tool_call.function.name
            )));
        }
    };

    // Prepare context for transform evaluation
    let last_result = Arc::new(
        ctx.previous_result
            .as_ref()
            .cloned()
            .unwrap_or_else(|| to_raw_value(&serde_json::Value::Null)),
    );

    let flow_inputs = ctx
        .flow_context
        .flow_inputs
        .as_ref()
        .map(|args| Marc::new(args.clone()));

    let no_inputs = HashMap::new();
    let sources =
        ReferenceSources::new(ctx.flow_context.flow_inputs.as_ref().unwrap_or(&no_inputs));

    // Evaluate each input transform and merge with AI-provided args
    for (key, transform) in input_transforms.iter() {
        // We skip static empty / null values, those are the one the AI will fill in
        if !transform.is_completed() {
            continue;
        }
        let result = evaluate_input_transform::<Box<RawValue>>(
            transform,
            last_result.clone(),
            flow_inputs.clone(),
            None,
            Some(ctx.client),
            ctx.id_context.as_ref(),
        )
        .await?;
        if let InputTransform::Javascript { expr } = transform {
            check_built_reference(&sources, &result, expr, || {
                format!("Tool `{}`, input `{key}`", tool_call.function.name)
            })?;
        }

        tool_call_args.insert(key.clone(), result);
    }

    let job_payload = match tool_value {
        FlowModuleValue::Script { path: script_path, hash: script_hash, tag_override, .. } => {
            script_to_payload(
                script_hash,
                script_path,
                ctx.db,
                ctx.job,
                tool_module,
                tag_override,
                tool_module.apply_preprocessor,
            )
            .await?
        }
        FlowModuleValue::RawScript {
            path,
            content,
            language,
            lock,
            tag,
            concurrency_settings,
            ..
        } => {
            let path = path
                .unwrap_or_else(|| format!("{}/tools/{}", ctx.job.runnable_path(), tool_module.id));
            raw_script_to_payload(
                path,
                content,
                language,
                lock,
                concurrency_settings,
                tool_module,
                tag,
                tool_module.delete_after_use.unwrap_or(false),
                None,
            )
        }
        FlowModuleValue::FlowScript { id, language, concurrency_settings, tag, .. } => {
            let path = format!("{}/tools/{}", ctx.job.runnable_path(), tool_module.id);
            JobPayloadWithTag {
                payload: JobPayload::FlowScript {
                    id,
                    language,
                    concurrency_settings: concurrency_settings.into(),
                    cache_ttl: tool_module.cache_ttl.map(|x| x as i32),
                    cache_ignore_s3_path: tool_module.cache_ignore_s3_path.clone(),
                    dedicated_worker: None,
                    path,
                },
                tag: tag.clone(),
                delete_after_use: tool_module.delete_after_use.unwrap_or(false),
                delete_after_secs: None,
                timeout: None,
                on_behalf_of: None,
            }
        }
        FlowModuleValue::AIAgent { tools: sub_tools, .. } => {
            let has_nested_agent_tools = sub_tools.iter().any(|t| {
                matches!(
                    t.value,
                    windmill_common::flows::ToolValue::FlowModule(
                        FlowModuleValue::AIAgent { .. } | FlowModuleValue::AIDecision { .. }
                    )
                )
            });
            if has_nested_agent_tools {
                return Err(Error::internal_err(
                    "AI agent tools cannot be nested beyond 2 levels. The nested agent tool contains \
                     AI agent or AI decision sub-tools, which would exceed the maximum nesting depth.".to_string()
                ));
            }
            let path = format!("{}/tools/{}", ctx.job.runnable_path(), tool_module.id);
            JobPayloadWithTag {
                payload: JobPayload::AIAgent { path },
                tag: None,
                delete_after_use: tool_module.delete_after_use.unwrap_or(false),
                delete_after_secs: None,
                timeout: None,
                on_behalf_of: None,
            }
        }
        // Runs as an AI agent job, whose handler finds this tool on the calling agent and answers
        // it as a decision.
        FlowModuleValue::AIDecision { tag, .. } => JobPayloadWithTag {
            payload: JobPayload::AIAgent {
                path: format!("{}/tools/{}", ctx.job.runnable_path(), tool_module.id),
            },
            tag: tag.filter(|t| !t.trim().is_empty()),
            delete_after_use: tool_module.delete_after_use.unwrap_or(false),
            delete_after_secs: None,
            timeout: None,
            on_behalf_of: None,
        },
        _ => {
            return Err(Error::internal_err(format!(
                "Unsupported tool: {}",
                tool_call.function.name
            )));
        }
    };

    let (email, permissioned_as) = if let Some(on_behalf_of) = job_payload.on_behalf_of.as_ref() {
        (&on_behalf_of.email, on_behalf_of.permissioned_as.clone())
    } else {
        (
            &ctx.job.permissioned_as_email,
            ctx.job.permissioned_as.to_owned(),
        )
    };

    // A tool running as another identity than the agent takes from it only what the agent's
    // identity may choose, as a flow step does.
    if permissioned_as != ctx.job.permissioned_as {
        let log;
        (tool_call_args, log) = windmill_queue::schedule::args_chosen_by(
            &mut *ctx.db.acquire().await?,
            &ctx.job.workspace_id,
            &ctx.job.permissioned_as,
            &permissioned_as,
            &format!("Tool `{}`", tool_call.function.name),
            tool_call_args,
        )
        .await?;
        if let Some(log) = log {
            append_logs(&ctx.job.id, &ctx.job.workspace_id, log, ctx.conn).await;
        }
    }

    let push_args = PushArgs { args: &tool_call_args, extra: None };

    // The agent's tag stands in for the flow's, as a sub-flow's does for its own steps.
    let tool_tag = resolve_flow_step_tag(
        false,
        &ctx.job.tag,
        &ctx.job.workspace_id,
        ctx.preserve_step_tags,
        job_payload.tag.as_deref(),
        windmill_queue::tags::dev_flow_tag_suffix(&ctx.job.workspace_id, &ctx.job.tag, ctx.db)
            .await?
            .as_deref(),
    );
    if tool_tag.as_deref().is_some_and(tag_reads_flow_expr) {
        append_logs(
            &ctx.job.id,
            &ctx.job.workspace_id,
            format!(
                "Tool '{}' is tagged with `$flow_expr[...]`, which AI agent tools do not resolve, so it runs on its default tag.\n",
                tool_call.function.name
            ),
            ctx.conn,
        )
        .await;
    }

    // A tool's own tag routes its job, so like any tag the caller chose it must pass the
    // workspace's custom tag restrictions. The agent's tag was already checked when it was pushed.
    if let Some(tag) = tool_tag.as_deref() {
        if resolve_push_tag(tag, &push_args, &ctx.job.workspace_id, ctx.db)
            .await
            .is_some_and(|resolved| resolved != ctx.job.tag)
        {
            let is_super_admin = windmill_common::auth::is_super_admin_in_workspace(
                ctx.db,
                email,
                &ctx.job.workspace_id,
            )
            .await?;
            let checked = check_tag_available_for_push(
                ctx.db,
                &ctx.job.workspace_id,
                tag,
                &push_args,
                is_super_admin,
                None,
            )
            .await;
            windmill_common::auth::explain_tag_refusal(
                ctx.db,
                email,
                &ctx.job.workspace_id,
                checked,
            )
            .await
            .map_err(|e| match e {
                Error::BadRequest(msg) => Error::BadRequest(format!(
                    "tool '{}' cannot run on tag '{tag}': {msg}",
                    tool_call.function.name
                )),
                e => e,
            })?;
        }
    }

    let mut tx = ctx.db.begin().await?;

    let job_perms =
        windmill_common::auth::get_job_perms(&mut *tx, &ctx.job.id, &ctx.job.workspace_id)
            .await?
            .map(|x| x.into());

    let job_priority = tool_module
        .priority
        .or(windmill_common::queue::passed_on_priority(ctx.job.priority));

    let tx = PushIsolationLevel::Transaction(tx);
    let (uuid, tx) = push(
        ctx.db,
        tx,
        &ctx.job.workspace_id,
        job_payload.payload,
        push_args,
        &ctx.job.created_by,
        email,
        permissioned_as,
        Some(&format!("job-span-{}", ctx.job.id)),
        None,
        None,
        ctx.job.schedule_path(),
        Some(ctx.job.id),
        ctx.job.root_job.or(Some(ctx.job.id)),
        ctx.job.flow_innermost_root_job.or(Some(ctx.job.id)),
        Some(job_id),
        false,
        false,
        None,
        ctx.job.visible_to_owner,
        tool_tag,
        job_payload.timeout,
        None,
        job_priority,
        job_perms.as_ref(),
        false,
        None,
        None,
        None,
        // A tool never holds a wider token than the agent calling it, and its own setting
        // narrows that further.
        windmill_common::scopes::intersect_job_token_scopes(
            ctx.job.job_token_scopes.as_deref(),
            windmill_common::scopes::step_job_token_scopes(tool_module.job_token_scopes.as_deref())
                .as_deref(),
        )
        .as_deref(),
    )
    .await?;

    let mut tx = tx;
    let reserved = if reserved {
        let tags = local_tool_tags();
        // Reserve a supported first tool before commit so other workers cannot race it.
        let claimed = sqlx::query!(
            "UPDATE v2_job_queue SET worker = $1, running = true, started_at = now()
            WHERE id = $2 AND tag = ANY($3)",
            ctx.worker_name,
            uuid,
            &tags,
        )
        .execute(&mut *tx)
        .await?
        .rows_affected()
            == 1;
        if claimed {
            sqlx::query!("UPDATE v2_job_runtime SET ping = now() WHERE id = $1", uuid)
                .execute(&mut *tx)
                .await?;
        }
        claimed
    } else {
        false
    };
    tx.commit().await?;
    Ok((uuid, reserved))
}

fn local_tool_tags() -> Vec<String> {
    WORKER_CONFIG
        .load()
        .priority_tags_sorted
        .iter()
        .flat_map(|group| group.tags.iter().cloned())
        .collect()
}

fn spawn_local_tool(
    ctx: &ToolExecutionContext<'_>,
    tool_job: MiniPulledJob,
    reserved: bool,
) -> tokio::task::JoinHandle<Result<OccupancyMetrics, Error>> {
    let mut tool_job = Arc::new(tool_job);

    // Spawn handle_queued_job on separate task to prevent tokio stack overflow
    // Clone everything needed for the spawned task
    let db = ctx.db.clone();
    let conn_spawn = ctx.conn.clone();
    let hostname_spawn = ctx.hostname.to_string();
    let worker_name_spawn = ctx.worker_name.to_string();
    let worker_dir_spawn = ctx.worker_dir.to_string();
    let base_internal_url_spawn = ctx.base_internal_url.to_string();
    let job_completed_tx = ctx.job_completed_tx.clone();
    let mut occupancy_metrics_spawn = ctx.occupancy_metrics.clone();
    let mut killpill_rx_spawn = ctx.killpill_rx.resubscribe();

    // Spawn on separate tokio task with fresh stack
    let join_handle = tokio::task::spawn(async move {
        #[cfg(feature = "benchmark")]
        let mut bench_spawn = windmill_common::bench::BenchmarkIter::new();

        let result = async {
            if reserved {
                loop {
                    let queued = get_mini_pulled_job(&db, &tool_job.id)
                        .await?
                        .ok_or_else(|| Error::AlreadyCompleted("Tool job already completed".to_string()))?;
                    tool_job = Arc::new(queued);
                    sqlx::query!(
                        "UPDATE v2_job_runtime SET ping = now() WHERE id = $1",
                        tool_job.id,
                    )
                    .execute(&db)
                    .await?;
                    if try_admit_owned_job(&db, &tool_job).await? {
                        let started_at = sqlx::query_scalar!(
                            "UPDATE v2_job_queue SET started_at = now() WHERE id = $1 RETURNING started_at",
                            tool_job.id,
                        )
                        .fetch_optional(&db)
                        .await?
                        .flatten();
                        Arc::make_mut(&mut tool_job).started_at = started_at;
                        break;
                    }
                    tokio::time::sleep(Duration::from_secs(1)).await;
                }
            }
            let perms =
                windmill_common::auth::get_job_perms(&db, &tool_job.id, &tool_job.workspace_id).await?;
            let token = windmill_queue::create_token(&db, &tool_job, perms).await;
            let client_spawn = AuthedClient::new(
                base_internal_url_spawn.clone(),
                tool_job.workspace_id.clone(),
                token,
                None,
            );
            let job_dir = create_job_dir(&worker_dir_spawn, tool_job.id).await;

            let span = create_span_with_name(
                &tool_job,
                &worker_name_spawn,
                Some(&hostname_spawn),
                "job",
            );
            let log_ctx =
                log_context_for_job(&tool_job, &worker_name_spawn, Some(&hostname_spawn));
            windmill_common::log_context::with_log_context(
                log_ctx,
                async {
                    let result = Box::pin(handle_queued_job(
                        tool_job.clone(),
                        None,
                        None,
                        None,
                        None,
                        &conn_spawn,
                        &client_spawn,
                        &hostname_spawn,
                        &worker_name_spawn,
                        &worker_dir_spawn,
                        &job_dir,
                        None,
                        &base_internal_url_spawn,
                        job_completed_tx,
                        &mut occupancy_metrics_spawn,
                        &mut killpill_rx_spawn,
                        None,
                        None,
                        #[cfg(feature = "benchmark")]
                        &mut bench_spawn,
                    ))
                    .await;
                    record_job_span_status(&result);
                    result
                }
                .instrument(span),
            )
            .await
        }
        .await;

        match result {
            Err(err) => {
                let err_string = format!("{}: {}", err.name(), err);
                handle_non_flow_job_error(
                    &db,
                    &MiniCompletedJob::from(tool_job),
                    0,
                    None,
                    err_string,
                    windmill_common::worker::error_to_value(&err),
                    &worker_name_spawn,
                )
                .await?;
            }
            Ok(_) => {}
        }
        Ok(occupancy_metrics_spawn)
    });

    // Register abort handle so the task can be killed on force-cancel
    let abort_handle = join_handle.abort_handle();
    // unwrap safe: lock is only held briefly for push/drain, no panic possible inside
    ctx.tool_abort_handles.lock().unwrap().push(abort_handle);
    join_handle
}

async fn execute_windmill_tools(
    ctx: &mut ToolExecutionContext<'_>,
    batch: &[(&OpenAIToolCall, &Tool)],
    actions: &mut Vec<AgentAction>,
    messages: &mut Vec<OpenAIMessage>,
    started: &mut Vec<BackgroundJob>,
    final_events_str: &mut String,
) -> Result<(), Error> {
    let mut job_ids = Vec::with_capacity(batch.len());
    let mut action_indexes = Vec::with_capacity(batch.len());
    // When a call still running is answered as a background one. Such a job never runs in this
    // worker's process, which could not release the worker while it runs: the agent may park.
    let mut detach_at = Vec::with_capacity(batch.len());
    let mut local = None;
    for (index, (call, tool)) in batch.iter().enumerate() {
        if index > 0 {
            if let Some(processor) = ctx.stream_event_processor {
                processor
                    .send(
                        StreamingEvent::ToolExecution {
                            call_id: call.id.clone(),
                            function_name: call.function.name.clone(),
                        },
                        final_events_str,
                    )
                    .await?;
            }
        }
        let job_id = ulid::Ulid::new().into();
        let detach_after = tool.background_after_secs;
        let (id, reserved) = enqueue_windmill_tool(
            ctx,
            call,
            tool,
            actions,
            job_id,
            index == 0 && detach_after.is_none(),
        )
        .await?;
        job_ids.push(id);
        action_indexes.push(actions.len() - 1);
        detach_at
            .push(detach_after.map(|secs| Instant::now() + Duration::from_secs(u64::from(secs))));
        if reserved {
            let job = get_mini_pulled_job(ctx.db, &id)
                .await?
                .ok_or_else(|| Error::internal_err("Reserved tool job not found".to_string()))?;
            local = Some(spawn_local_tool(ctx, job, true));
        }
    }

    let mut results: HashMap<Uuid, (bool, String)> = HashMap::new();
    let mut next_result = 0;
    let mut poll = tokio::time::interval(Duration::from_millis(100));
    poll.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);

    while next_result < batch.len() || local.is_some() {
        tokio::select! {
            result = async { local.as_mut().unwrap().await }, if local.is_some() => {
                local = None;
                let metrics = result.map_err(|e| Error::internal_err(format!("Tool task failed: {e}")))??;
                ctx.occupancy_metrics.total_duration_of_running_jobs = metrics.total_duration_of_running_jobs;
                ctx.tool_abort_handles.lock().unwrap().retain(|handle| !handle.is_finished());
            }
            _ = poll.tick() => {}
        }

        let pending: Vec<Uuid> = job_ids[next_result..]
            .iter()
            .filter(|id| !results.contains_key(id))
            .copied()
            .collect();
        if !pending.is_empty() {
            let completed = sqlx::query!(
                "SELECT id, status IN ('success', 'skipped') AS \"success!\", result AS \"result: Json<Box<RawValue>>\"
                FROM v2_job_completed WHERE workspace_id = $1 AND id = ANY($2)",
                ctx.job.workspace_id,
                &pending,
            ).fetch_all(ctx.db).await?;
            for completed in completed {
                let index = job_ids
                    .iter()
                    .position(|id| *id == completed.id)
                    .ok_or_else(|| Error::internal_err("Unexpected tool completion".to_string()))?;
                let (call, tool) = batch[index];
                let result = completed
                    .result
                    .map(|value| value.0)
                    .unwrap_or_else(|| to_raw_value(&serde_json::Value::Null));
                // A nested agent's or a decision's result is an envelope; the model sees `output`.
                let is_agent = tool.module.as_ref().is_some_and(|module| {
                    matches!(
                        module.get_value(),
                        Ok(FlowModuleValue::AIAgent { .. } | FlowModuleValue::AIDecision { .. })
                    )
                });
                let content = if is_agent && completed.success {
                    extract_ai_agent_output(&result).unwrap_or_else(|| result.get().to_string())
                } else {
                    result.get().to_string()
                };
                if let Some(processor) = ctx.stream_event_processor {
                    processor
                        .send(
                            StreamingEvent::ToolResult {
                                call_id: call.id.clone(),
                                function_name: call.function.name.clone(),
                                result: content.clone(),
                                success: completed.success,
                            },
                            final_events_str,
                        )
                        .await?;
                }
                results.insert(completed.id, (completed.success, content));
            }
        }

        // Transcript rows, model messages, and positional action statuses share call order.
        while next_result < batch.len() {
            let job_id = job_ids[next_result];
            let (call, tool) = batch[next_result];
            let Some((success, content)) = results.remove(&job_id) else {
                if !detach_at[next_result].is_some_and(|at| Instant::now() >= at) {
                    break;
                }
                let secs = tool.background_after_secs.unwrap_or_default();
                let content = format!(
                    "Not finished after {secs}s, so it continues in the background as job \
                     {job_id}. Its result arrives in a later message: keep working meanwhile, or \
                     finish your answer and you will continue once it is in."
                );
                let row = format!(
                    "Moved {} to the background after {secs}s",
                    call.function.name
                );
                let action_index = action_indexes[next_result];
                started.push(
                    answer_in_background(
                        ctx,
                        call,
                        tool,
                        actions,
                        messages,
                        job_id,
                        action_index,
                        content,
                        row,
                    )
                    .await?,
                );
                next_result += 1;
                continue;
            };
            let module = tool
                .module
                .as_ref()
                .ok_or_else(|| Error::internal_err("Windmill tool has no module".to_string()))?;
            messages.push(OpenAIMessage {
                role: "tool".to_string(),
                content: Some(OpenAIContent::Text(content.clone())),
                tool_call_id: Some(call.id.clone()),
                agent_action: Some(AgentAction::ToolCall {
                    job_id,
                    function_name: call.function.name.clone(),
                    module_id: module.id.clone(),
                }),
                ..Default::default()
            });
            if let Some(parent) = ctx.parent_job {
                update_flow_status_module_with_actions_success(ctx.db, parent, success).await?;
            }
            let (content, extras) = windmill_tool_row(call, success, &content);
            add_tool_message_to_chat(ctx, Some(job_id), &content, success, Some(extras)).await;
            next_result += 1;
        }

        if local.is_none() && next_result < batch.len() {
            let pending: Vec<Uuid> = (next_result..batch.len())
                .filter(|&i| detach_at[i].is_none() && !results.contains_key(&job_ids[i]))
                .map(|i| job_ids[i])
                .collect();
            if !pending.is_empty() {
                local = claim_local_tool(ctx, &pending).await?;
            }
        }
    }
    Ok(())
}

async fn claim_local_tool(
    ctx: &ToolExecutionContext<'_>,
    pending: &[Uuid],
) -> Result<Option<tokio::task::JoinHandle<Result<OccupancyMetrics, Error>>>, Error> {
    let query = (
        String::new(),
        make_tool_job_pull_query(pending, &local_tool_tags()),
    );
    #[cfg(feature = "benchmark")]
    let mut bench = windmill_common::bench::BenchmarkIter::new();
    let mut pulled = pull(
        ctx.db,
        false,
        ctx.worker_name,
        Some(&query),
        #[cfg(feature = "benchmark")]
        &mut bench,
    )
    .await?;
    if let Err(err) = pulled.maybe_apply_debouncing(ctx.db).await {
        pulled.error_while_preprocessing = Some(err.to_string().into());
    }
    match pulled.to_pulled_job() {
        Ok(job) => Ok(job.map(|job| spawn_local_tool(ctx, job.job, false))),
        Err(
            windmill_queue::PulledJobResultToJobErr::MissingConcurrencyKey(job)
            | windmill_queue::PulledJobResultToJobErr::ErrorWhilePreprocessing(job),
        ) => {
            ctx.job_completed_tx.send_job(job, true).await?;
            Ok(None)
        }
    }
}

/// Extract the `output` field of an `AIAgentResult` envelope, serialized back to JSON.
/// Returns `None` if the result is not a JSON object carrying an `output` field.
fn extract_ai_agent_output(result: &RawValue) -> Option<String> {
    serde_json::from_str::<HashMap<String, &RawValue>>(result.get())
        .ok()?
        .get("output")
        .map(|output| output.get().to_string())
}

/// A Windmill tool's conversation row: worded from the tool, carrying the model's call and
/// the exact text the model got back, the same text agent memory keeps for that tool
/// message, so a card needs no job fetch. The call is the model's arguments, not the job's
/// args: the step's input transforms add inputs the model never wrote.
fn windmill_tool_row(
    tool_call: &OpenAIToolCall,
    success: bool,
    sent_to_model: &str,
) -> (String, MessageExtras) {
    let content = if success {
        format!("Used {} tool", tool_call.function.name)
    } else {
        format!("Error executing {}", tool_call.function.name)
    };
    let extras = MessageExtras {
        tool_arguments: Some(tool_call.function.arguments.clone()),
        tool_result: Some(sent_to_model.to_string()),
        ..Default::default()
    };
    (content, extras)
}

/// Add tool message to conversation if chat is enabled
async fn add_tool_message_to_chat(
    ctx: &mut ToolExecutionContext<'_>,
    // The tool's own job where it has one, else the agent's, which is the job it ran inside.
    tool_job_id: Option<Uuid>,
    content: &str,
    success: bool,
    // The model's call and what it got back; every tool row carries both.
    extras: Option<MessageExtras>,
) {
    if ctx.omit_output_from_conversation {
        return;
    }
    let extras = match ctx.reasoning.take() {
        Some(reasoning) => {
            Some(MessageExtras { reasoning: Some(reasoning), ..extras.unwrap_or_default() })
        }
        None => extras,
    };

    let chat_enabled = ctx
        .flow_context
        .run_status
        .as_ref()
        .and_then(|fs| fs.chat_input_enabled)
        .unwrap_or(false);
    if chat_enabled {
        if let Some(memory_id) = ctx
            .flow_context
            .run_status
            .as_ref()
            .and_then(|fs| fs.memory_id)
        {
            let effective_step_id = ctx
                .flow_step_id_override
                .or(ctx.job.flow_step_id.as_deref());
            let step_name = get_step_name_from_flow(ctx.summary.as_deref(), effective_step_id);

            // created_seq defines transcript order, so these writes must stay sequential.
            if let Err(e) = add_message_to_conversation(
                ctx.db,
                &memory_id,
                tool_job_id,
                get_root_job_id(ctx.job),
                content,
                MessageType::Tool,
                &step_name,
                success,
                extras.as_ref(),
            )
            .await
            {
                tracing::warn!(
                    "Failed to add tool message to conversation {}: {}",
                    memory_id,
                    e
                );
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{extract_ai_agent_output, interpolating_args, windmill_tool_row};
    use serde_json::value::RawValue;
    use windmill_ai::ai_types::{OpenAIFunction, OpenAIToolCall};

    #[test]
    fn a_windmill_tool_row_carries_the_models_call_and_what_it_got_back() {
        let tool_call = OpenAIToolCall {
            id: "call_1".to_string(),
            function: OpenAIFunction {
                name: "get_price".to_string(),
                arguments: r#"{"item":"widget"}"#.to_string(),
            },
            r#type: "function".to_string(),
            extra_content: None,
        };

        let (content, extras) = windmill_tool_row(&tool_call, true, r#"{"price":42}"#);
        assert_eq!(content, "Used get_price tool");
        assert_eq!(
            extras.tool_arguments.as_deref(),
            Some(r#"{"item":"widget"}"#)
        );
        assert_eq!(extras.tool_result.as_deref(), Some(r#"{"price":42}"#));

        let (content, extras) =
            windmill_tool_row(&tool_call, false, "Error running tool: ExecutionErr: boom");
        assert_eq!(content, "Error executing get_price");
        assert_eq!(
            extras.tool_arguments.as_deref(),
            Some(r#"{"item":"widget"}"#)
        );
        assert_eq!(
            extras.tool_result.as_deref(),
            Some("Error running tool: ExecutionErr: boom")
        );
    }

    #[test]
    fn only_calls_that_need_a_person_wait_for_one() {
        use super::{plan_calls, ApprovalGate};
        use crate::ai::pause::PendingRequest;
        use windmill_ai::types::{Tool, ToolDef, ToolDefFunction};
        let tool = |name: &str, requires_approval: bool, question: bool| Tool {
            module: None,
            def: ToolDef {
                r#type: "function".to_string(),
                function: ToolDefFunction {
                    name: name.to_string(),
                    description: None,
                    parameters: RawValue::from_string("{}".to_string()).unwrap(),
                },
            },
            mcp_source: None,
            requires_approval,
            question_timeout_secs: question.then_some(60),
            background_after_secs: None,
        };
        let call = |id: &str, name: &str| OpenAIToolCall {
            id: id.to_string(),
            function: OpenAIFunction {
                name: name.to_string(),
                arguments: r#"{"question":"which one?"}"#.to_string(),
            },
            r#type: "function".to_string(),
            extra_content: None,
        };
        let tools = [
            tool("list", false, false),
            tool("delete", true, false),
            tool("ask", false, true),
        ];
        let ids =
            |calls: &[&OpenAIToolCall]| calls.iter().map(|c| c.id.clone()).collect::<Vec<_>>();

        let calls = [
            call("1", "list"),
            call("2", "delete"),
            call("3", "ask"),
            call("4", "delete"),
            call("5", "answer"),
        ];
        let plan = plan_calls(&calls, &tools, &ApprovalGate::Ask, Some("answer"));
        assert_eq!(ids(&plan.to_run), ["1"]);
        assert_eq!(ids(&plan.deferred), ["2", "4"]);
        assert_eq!(
            plan.refusals
                .iter()
                .map(|(c, _)| c.id.as_str())
                .collect::<Vec<_>>(),
            ["3", "5"]
        );
        let pause = plan.pause.unwrap();
        assert_eq!(pause.call_id, "2");
        assert!(matches!(pause.request, PendingRequest::Approval { calls } if calls.len() == 2));

        let calls = [call("1", "ask"), call("2", "list"), call("3", "ask")];
        let plan = plan_calls(&calls, &tools, &ApprovalGate::Ask, Some("answer"));
        assert_eq!(ids(&plan.to_run), ["2"]);
        assert_eq!(ids(&plan.deferred), ["1"]);
        assert_eq!(plan.refusals.len(), 1);

        let calls = [call("1", "delete"), call("2", "gone")];
        let plan = plan_calls(&calls, &tools, &ApprovalGate::Answered(None), None);
        assert_eq!(ids(&plan.to_run), ["1"]);
        assert_eq!(plan.refusals[0].0.id, "2");
        let plan = plan_calls(
            &calls,
            &tools,
            &ApprovalGate::Answered(Some("rejected")),
            None,
        );
        assert!(plan.to_run.is_empty() && plan.refusals.len() == 2);
    }

    #[test]
    fn a_model_written_reference_is_caught_however_it_is_spelled() {
        let call = |arguments: &str| OpenAIToolCall {
            id: "call_1".to_string(),
            function: OpenAIFunction { name: "t".to_string(), arguments: arguments.to_string() },
            r#type: "function".to_string(),
            extra_content: None,
        };
        assert!(interpolating_args(&call(r#"{"x":"$var:u/a/s"}"#)));
        assert!(interpolating_args(&call(
            r#"{"x":{"y":["\u0024res:u/a/r"]}}"#
        )));
        assert!(!interpolating_args(&call(r#"{"x":"$5 and var: 3"}"#)));
    }

    #[test]
    fn a_tool_job_gets_only_the_inputs_the_model_was_offered() {
        use super::model_tool_call_args;
        use windmill_ai::types::{Tool, ToolDef, ToolDefFunction};
        let tool = |schema: &str| Tool {
            module: None,
            def: ToolDef {
                r#type: "function".to_string(),
                function: ToolDefFunction {
                    name: "t".to_string(),
                    description: None,
                    parameters: RawValue::from_string(schema.to_string()).unwrap(),
                },
            },
            mcp_source: None,
            requires_approval: false,
            question_timeout_secs: None,
            background_after_secs: None,
        };
        let call = |arguments: &str| OpenAIToolCall {
            id: "call_1".to_string(),
            function: OpenAIFunction { name: "t".to_string(), arguments: arguments.to_string() },
            r#type: "function".to_string(),
            extra_content: None,
        };
        let keys = |schema: &str, arguments: &str| {
            let mut keys = model_tool_call_args(&call(arguments), &tool(schema))
                .unwrap()
                .into_keys()
                .collect::<Vec<_>>();
            keys.sort();
            keys
        };

        let script = r#"{"type":"object","properties":{"check":{"type":"string"}}}"#;
        assert_eq!(
            keys(
                script,
                r#"{"check":"disk","_ENTRYPOINT_OVERRIDE":"_run","_ENTRYPOINT_OVERRIDE\u0000":"_run","_TEMP_SCRIPT_REFS":{},"argv":[]}"#
            ),
            ["check"]
        );
        let agent = r#"{"type":"object","properties":{"user_message":{"type":"string"}}}"#;
        assert_eq!(
            keys(
                agent,
                r#"{"user_message":"hi","memory":{"kind":"auto","memory_id":"x"}}"#
            ),
            ["user_message"]
        );
        assert!(keys("{}", r#"{"x":1}"#).is_empty());
        assert!(keys(script, "").is_empty());
    }

    #[test]
    fn extracts_only_the_output_of_an_agent_result() {
        let envelope = RawValue::from_string(
            r#"{"output":{"answer":"42"},"messages":[{"role":"user","content":"hi"}],"wm_stream":"...","usage":{"total_tokens":10}}"#
                .to_string(),
        )
        .unwrap();
        assert_eq!(
            extract_ai_agent_output(&envelope).as_deref(),
            Some(r#"{"answer":"42"}"#)
        );

        let not_an_envelope = RawValue::from_string(r#"["a"]"#.to_string()).unwrap();
        assert_eq!(extract_ai_agent_output(&not_an_envelope), None);
    }
}
