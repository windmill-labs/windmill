//! The `ai_token_usage` accumulator behind the workspace AI usage view. Rows hold
//! token counts only; prices are applied when the usage is read.

use std::collections::HashMap;

use windmill_common::{db::DB, error::Result};

use crate::types::TokenUsage;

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
#[derive(PartialEq, Eq, Hash, Default)]
pub struct UsageKey {
    pub provider: String,
    pub model: String,
    pub session_id: String,
    pub step: String,
    pub agent: String,
}

/// Add usage to the workspace's accumulator. `source` is `chat` or `agent`. Performs no authorization: the caller MUST have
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
