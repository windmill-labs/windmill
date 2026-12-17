//! The `ai_token_usage` accumulator behind the workspace AI usage view. Rows hold
//! token counts only; prices are applied when the usage is read.

use std::collections::HashMap;

use serde::Deserialize;
use uuid::Uuid;
use windmill_common::{db::DB, error::Result};

use crate::{
    sse::{AnthropicUsage, OpenAIChatUsage, OpenAIResponsesUsage},
    types::TokenUsage,
};

/// Each column maps to exactly one price: `input` is the uncached part of the prompt.
#[derive(Default)]
pub struct UsageTotals {
    pub input: i64,
    pub cache_read: i64,
    pub cache_write: i64,
    pub output: i64,
    /// What the provider billed back, for the few that report it.
    pub reported_cost: Option<i64>,
    pub requests: i64,
}

impl TokenUsage {
    /// `input_tokens` is the whole prompt with the cache counts inside it; the
    /// accumulator stores the uncached remainder, as the chat's `billedTokens` does.
    pub fn billed(&self, requests: i64) -> UsageTotals {
        let cache_read = self.cache_read_input_tokens.unwrap_or(0).max(0) as i64;
        let cache_write = self.cache_write_input_tokens.unwrap_or(0).max(0) as i64;
        UsageTotals {
            input: (self.input_tokens.unwrap_or(0) as i64 - cache_read - cache_write).max(0),
            cache_read,
            cache_write,
            output: self.output_tokens.unwrap_or(0).max(0) as i64,
            reported_cost: None,
            requests,
        }
    }
}

/// What one accumulator row is for, within a workspace, user, day and source. `step` is the
/// step an agent step's spend is filed under and `agent` the saved agent it ran as; both empty for the chat.
/// A script's row names where it ran in `step`, and what it ran as in `agent`: `script:<path>`
/// for a saved script, `app:<path>` for an app's runnable, empty for a flow's inline step.
#[derive(PartialEq, Eq, Hash, Default)]
pub struct UsageKey {
    pub provider: String,
    pub model: String,
    pub session_id: String,
    pub step: String,
    pub agent: String,
}

/// Add usage to the workspace's accumulator. `source` is `chat`, `agent` or `script`. Performs no authorization: the caller MUST have
/// authenticated `email` as a member of `w_id` (the request's own user, or the user a
/// job runs as), never taken either from a request body.
pub async fn record_token_usage(
    db: &DB,
    w_id: &str,
    email: &str,
    source: &str,
    rows: HashMap<UsageKey, UsageTotals>,
) -> Result<()> {
    if rows.is_empty() {
        return Ok(());
    }
    let mut providers = Vec::with_capacity(rows.len());
    let mut models = Vec::with_capacity(rows.len());
    let mut session_ids = Vec::with_capacity(rows.len());
    let mut steps = Vec::with_capacity(rows.len());
    let mut agents = Vec::with_capacity(rows.len());
    let mut inputs = Vec::with_capacity(rows.len());
    let mut cache_reads = Vec::with_capacity(rows.len());
    let mut cache_writes = Vec::with_capacity(rows.len());
    let mut outputs = Vec::with_capacity(rows.len());
    let mut reported_costs: Vec<Option<i64>> = Vec::with_capacity(rows.len());
    let mut requests = Vec::with_capacity(rows.len());
    for (key, totals) in rows {
        providers.push(key.provider);
        models.push(key.model);
        session_ids.push(key.session_id);
        steps.push(key.step);
        agents.push(key.agent);
        inputs.push(totals.input);
        cache_reads.push(totals.cache_read);
        cache_writes.push(totals.cache_write);
        outputs.push(totals.output);
        reported_costs.push(totals.reported_cost);
        requests.push(totals.requests);
    }

    sqlx::query!(
        "INSERT INTO ai_token_usage (workspace_id, email, source, provider, model, session_id, \
            step, agent, input_tokens, cache_read_tokens, cache_write_tokens, output_tokens, \
            reported_cost_nano_usd, requests)
         SELECT $1, $2, $3, * FROM UNNEST($4::text[], $5::text[], $6::text[], $7::text[], \
            $8::text[], $9::bigint[], $10::bigint[], $11::bigint[], $12::bigint[], $13::bigint[], \
            $14::bigint[])
         ON CONFLICT (workspace_id, day, email, provider, model, session_id, source, step, agent)
         DO UPDATE SET
            input_tokens = ai_token_usage.input_tokens + EXCLUDED.input_tokens,
            cache_read_tokens = ai_token_usage.cache_read_tokens + EXCLUDED.cache_read_tokens,
            cache_write_tokens = ai_token_usage.cache_write_tokens + EXCLUDED.cache_write_tokens,
            output_tokens = ai_token_usage.output_tokens + EXCLUDED.output_tokens,
            reported_cost_nano_usd = CASE
                WHEN EXCLUDED.reported_cost_nano_usd IS NULL
                    THEN ai_token_usage.reported_cost_nano_usd
                ELSE COALESCE(ai_token_usage.reported_cost_nano_usd, 0)
                    + EXCLUDED.reported_cost_nano_usd
            END,
            requests = ai_token_usage.requests + EXCLUDED.requests,
            updated_at = now()",
        w_id,
        email,
        source,
        &providers,
        &models,
        &session_ids,
        &steps,
        &agents,
        &inputs,
        &cache_reads,
        &cache_writes,
        &outputs,
        &reported_costs as &[Option<i64>],
        &requests
    )
    .execute(db)
    .await?;
    Ok(())
}

/// The step a job's spend is filed under: its path without the segments the flow engine adds for
/// each loop iteration and branch, so a step in a loop is one line rather than one per iteration.
/// Only segments that are such a job's own are dropped: a flow named like one keeps its name.
/// Performs no authorization: the caller MUST have taken `flow_job_id` from a job it already
/// knows to be in the workspace the usage is recorded in, never from a request.
pub async fn usage_step(db: &DB, step_path: &str, flow_job_id: Uuid) -> String {
    if !["/loop-", "/forloop-", "/branchone-", "/branchall-"]
        .iter()
        .any(|segment| step_path.contains(segment))
    {
        return step_path.to_string();
    }
    let found = sqlx::query!(
        r#"WITH RECURSIVE up AS (
            SELECT id, parent_job, runnable_path, 0 AS depth FROM v2_job WHERE id = $1
            UNION ALL
            SELECT p.id, p.parent_job, p.runnable_path, up.depth + 1
            FROM up JOIN v2_job p ON p.id = up.parent_job
            WHERE starts_with(up.runnable_path, p.runnable_path || '/')
                AND substr(up.runnable_path, length(p.runnable_path) + 2)
                    ~ '^(loop|forloop|branchone|branchall)-[0-9]+$'
        ), outer_job AS (SELECT id, runnable_path FROM up ORDER BY depth DESC LIMIT 1)
        SELECT (SELECT runnable_path FROM up WHERE depth = 0) AS inner_path,
            (SELECT runnable_path FROM outer_job) AS outer_path,
            (SELECT j.args ? $2 FROM v2_job j JOIN outer_job o ON o.id = j.id) AS is_eval"#,
        flow_job_id,
        windmill_common::flows::EVAL_RUN_ARG,
    )
    .fetch_one(db)
    .await;
    match found {
        Ok(row) => match (row.inner_path, row.outer_path) {
            (Some(inner), Some(outer)) if step_path.starts_with(&format!("{inner}/")) => {
                let step = format!("{outer}{}", &step_path[inner.len()..]);
                match row.is_eval {
                    Some(true) => eval_usage_step(&step).unwrap_or(step),
                    _ => step,
                }
            }
            _ => step_path.to_string(),
        },
        Err(e) => {
            tracing::error!("Failed to resolve the usage step of {step_path}: {e}");
            step_path.to_string()
        }
    }
}

/// The names an evaluation's agent step and judges are filed under in the usage, which the
/// usage panel reads. Their step ids in the run (`a`, `s_<id>`) are too short to tell apart from
/// a flow's own steps there.
pub const USAGE_EVAL_AGENT: &str = "__wm_eval_agent";
pub const USAGE_EVAL_JUDGE: &str = "__wm_eval_judge_";

fn eval_usage_step(step: &str) -> Option<String> {
    use windmill_common::flows::{EVAL_AGENT_STEP_ID, EVAL_JUDGE_STEP_PREFIX};
    let (flow, id) = step.rsplit_once('/')?;
    if id == EVAL_AGENT_STEP_ID {
        return Some(format!("{flow}/{USAGE_EVAL_AGENT}"));
    }
    let scorer = id.strip_prefix(EVAL_JUDGE_STEP_PREFIX)?;
    Some(format!("{flow}/{USAGE_EVAL_JUDGE}{scorer}"))
}

/// Whether a 400's body refuses `stream_options`, which not every OpenAI-compatible gateway accepts.
pub fn rejects_stream_usage(error_body: &str) -> bool {
    error_body.contains("stream_options")
        || error_body.contains("include_usage")
        || error_body.contains("Additional properties are not allowed")
}

/// The API a proxied call speaks, which decides where its response reports usage.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum UsageFormat {
    OpenAIChat,
    OpenAIResponses,
    Anthropic,
}

impl UsageFormat {
    pub fn of_path(ai_path: &str) -> Self {
        let path = ai_path.trim_end_matches('/');
        if path.ends_with("messages") {
            UsageFormat::Anthropic
        } else if path.ends_with("responses") {
            UsageFormat::OpenAIResponses
        } else {
            UsageFormat::OpenAIChat
        }
    }
}

/// A whole JSON response or one SSE payload: the usage is at the top, or inside the `response`
/// of the Responses API's `response.completed` and the `message` of Anthropic's `message_start`.
#[derive(Deserialize)]
struct Reported<U> {
    usage: Option<U>,
    choices: Option<Vec<serde::de::IgnoredAny>>,
    response: Option<Inner<U>>,
    message: Option<Inner<U>>,
}

#[derive(Deserialize)]
struct Inner<U> {
    usage: Option<U>,
}

/// The token usage a proxied response reports, read from its whole JSON body or from each of its
/// SSE `data:` payloads in turn.
pub struct UsageMeter {
    format: UsageFormat,
    reported: Option<TokenUsage>,
    anthropic: Option<AnthropicUsage>,
}

impl UsageMeter {
    pub fn new(format: UsageFormat) -> Self {
        Self { format, reported: None, anthropic: None }
    }

    /// Returns whether the payload is a chat completions chunk that only carries the usage, the
    /// one `stream_options.include_usage` adds.
    pub fn read(&mut self, data: &str) -> bool {
        if !data.contains("\"usage\"") {
            return false;
        }
        match self.format {
            UsageFormat::OpenAIChat => {
                let Ok(r) = serde_json::from_str::<Reported<OpenAIChatUsage>>(data) else {
                    return false;
                };
                if let Some(usage) = r.usage {
                    self.reported = Some(usage.to_token_usage());
                    return r.choices.is_some_and(|c| c.is_empty());
                }
            }
            UsageFormat::OpenAIResponses => {
                if let Ok(r) = serde_json::from_str::<Reported<OpenAIResponsesUsage>>(data) {
                    if let Some(usage) = r.usage.or(r.response.and_then(|r| r.usage)) {
                        self.reported = Some(usage.to_token_usage());
                    }
                }
            }
            UsageFormat::Anthropic => {
                if let Ok(r) = serde_json::from_str::<Reported<AnthropicUsage>>(data) {
                    if let Some(usage) = r.message.and_then(|m| m.usage) {
                        self.anthropic = Some(usage);
                    }
                    if let Some(usage) = r.usage {
                        AnthropicUsage::merge_into(&mut self.anthropic, usage);
                    }
                }
            }
        }
        false
    }

    pub fn usage(&self) -> Option<TokenUsage> {
        self.anthropic
            .clone()
            .map(AnthropicUsage::to_token_usage)
            .or_else(|| self.reported.clone())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn billed(format: &str, payloads: &[&str]) -> (i64, i64, i64, i64) {
        let mut meter = UsageMeter::new(UsageFormat::of_path(format));
        for p in payloads {
            meter.read(p);
        }
        let t = meter.usage().expect("usage").billed(1);
        (t.input, t.cache_read, t.cache_write, t.output)
    }

    #[test]
    fn files_an_evaluation_under_its_agent_and_judges() {
        assert_eq!(
            eval_usage_step("u/a/triage/a").as_deref(),
            Some("u/a/triage/__wm_eval_agent")
        );
        assert_eq!(
            eval_usage_step("u/a/triage/s_tone").as_deref(),
            Some("u/a/triage/__wm_eval_judge_tone")
        );
        assert_eq!(eval_usage_step("u/a/triage/ab"), None);
    }

    #[test]
    fn reads_usage_from_each_api() {
        let mut chat = UsageMeter::new(UsageFormat::OpenAIChat);
        assert!(!chat.read(r#"{"choices":[{"delta":{"content":"hi"}}],"usage":null}"#));
        assert!(chat.read(
            r#"{"choices":[],"usage":{"prompt_tokens":100,"completion_tokens":7,"prompt_tokens_details":{"cached_tokens":60}}}"#
        ));
        let t = chat.usage().unwrap().billed(1);
        assert_eq!((t.input, t.cache_read, t.output), (40, 60, 7));

        assert_eq!(
            billed(
                "messages",
                &[
                    r#"{"type":"message_start","message":{"usage":{"input_tokens":10,"output_tokens":1,"cache_read_input_tokens":50,"cache_creation_input_tokens":5}}}"#,
                    r#"{"type":"message_delta","usage":{"output_tokens":30}}"#,
                ]
            ),
            (10, 50, 5, 30)
        );
        assert_eq!(
            billed(
                "messages",
                &[r#"{"content":[],"usage":{"input_tokens":10,"output_tokens":3}}"#]
            ),
            (10, 0, 0, 3)
        );
        assert_eq!(
            billed(
                "responses",
                &[
                    r#"{"type":"response.completed","response":{"usage":{"input_tokens":20,"output_tokens":4,"input_tokens_details":{"cached_tokens":5}}}}"#
                ]
            ),
            (15, 5, 0, 4)
        );
    }
}
