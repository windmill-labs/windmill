use std::{
    collections::{BTreeMap, HashMap},
    time::Duration,
};

use rand::Rng;
use serde::{de::DeserializeOwned, Deserialize, Deserializer, Serialize, Serializer};
use serde_json::value::RawValue;
use sqlx::types::Json;
use sqlx::types::JsonRawValue;

use crate::{
    assets::AssetWithAltAccessType,
    more_serde::{default_empty_string, default_id, default_null, default_true, is_default},
    runnable_settings::{ConcurrencySettings, ConcurrencySettingsWithCustom, DebouncingSettings},
    scripts::{Schema, ScriptHash, ScriptLang},
    to_raw_value,
};

#[derive(Debug, Serialize, Deserialize, sqlx::FromRow)]
pub struct Flow {
    pub workspace_id: String,
    pub path: String,
    pub summary: String,
    pub description: String,
    pub value: Json<Box<JsonRawValue>>,
    pub edited_by: String,
    pub edited_at: chrono::DateTime<chrono::Utc>,
    pub archived: bool,
    pub schema: Option<Schema>,
    pub extra_perms: serde_json::Value,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub dedicated_worker: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tag: Option<String>,
    #[serde(skip_serializing_if = "is_none_or_false")]
    pub ws_error_handler_muted: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub timeout: Option<i32>,
    #[serde(skip_serializing_if = "is_none_or_false")]
    pub visible_to_runner_only: Option<bool>,
    /// Derived from `on_behalf_of` on the read paths, not selected. Kept in
    /// the response so clients written against the old shape keep working.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[sqlx(default)]
    pub on_behalf_of_email: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub on_behalf_of: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub labels: Option<Vec<String>>,
    /// Caps the scopes of the token minted for each job of this flow; `None` = unrestricted.
    #[sqlx(default)]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub job_token_scopes: Option<Vec<String>>,
    /// Labels inherited from the parent folder, computed at read time. Not stored on the flow row.
    #[sqlx(default)]
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub inherited_labels: Option<Vec<String>>,
}

#[derive(Serialize, sqlx::FromRow)]
pub struct FlowWithStarred {
    #[sqlx(flatten)]
    #[serde(flatten)]
    pub flow: Flow,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub starred: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub lock_error_logs: Option<String>,
    pub version_id: i64,
}

pub fn is_none_or_false(b: &Option<bool>) -> bool {
    b.is_none() || !b.unwrap()
}

fn is_false(b: &bool) -> bool {
    !*b
}

#[derive(Serialize, sqlx::FromRow)]
pub struct ListableFlow {
    pub workspace_id: String,
    pub path: String,
    pub summary: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    pub edited_by: Option<String>,
    pub edited_at: Option<chrono::DateTime<chrono::Utc>>,
    pub archived: bool,
    pub extra_perms: serde_json::Value,
    pub starred: bool,
    /// `Some(true)` only on synthesised draft-only rows; `None` on deployed rows.
    /// See ListableScript in scripts.rs.
    #[sqlx(default)]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub draft_only: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ws_error_handler_muted: Option<bool>,
    #[sqlx(default)]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub deployment_msg: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub labels: Option<Vec<String>>,
    /// Projected from the flow value so a list can mark a flow that opens as a
    /// chat without fetching every flow's value.
    #[sqlx(default)]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub chat_input_enabled: Option<bool>,
    /// True when the authed user has a draft for this flow (draft-only or layered
    /// over the deployed row). See ListableScript in scripts.rs.
    #[serde(default)]
    pub is_draft: bool,
    /// User-typed staged path from the draft JSON's `draft_path`; `None` = unchanged.
    /// See ListableScript in scripts.rs.
    #[sqlx(default)]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub draft_path: Option<String>,
    /// Per-path draft owners driving the home-page avatar circles.
    /// See ListableScript in scripts.rs.
    #[sqlx(default)]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub draft_users: Option<sqlx::types::Json<Vec<crate::user_drafts::DraftUserRef>>>,
    /// Labels inherited from the parent folder, computed at read time.
    #[sqlx(default)]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub inherited_labels: Option<Vec<String>>,
}

#[derive(Debug, Serialize, Deserialize, sqlx::FromRow)]
pub struct NewFlow {
    pub path: String,
    pub summary: String,
    pub description: Option<String>,
    #[serde(deserialize_with = "validate_flow_value")]
    pub value: Box<RawValue>,
    pub schema: Option<Schema>,
    pub tag: Option<String>,
    pub dedicated_worker: Option<bool>,
    pub timeout: Option<i32>,
    pub deployment_message: Option<String>,
    pub visible_to_runner_only: Option<bool>,
    pub on_behalf_of_email: Option<String>,
    /// Authorization identity to run as, paired with `on_behalf_of_email`. Both move
    /// together under the same `preserve_on_behalf_of` gate and must name the same user
    /// or group; `None` has it derived from that email rather than left unset.
    pub on_behalf_of: Option<String>,
    pub preserve_on_behalf_of: Option<bool>,
    pub ws_error_handler_muted: Option<bool>,
    #[serde(default)]
    pub labels: Option<Vec<String>>,
    /// Absent keeps the deployed flow's value, so a client unaware of the setting cannot
    /// drop a restriction by saving; `null` clears it.
    #[sqlx(skip)]
    #[serde(
        default,
        deserialize_with = "crate::more_serde::double_option",
        skip_serializing_if = "Option::is_none"
    )]
    pub job_token_scopes: Option<Option<Vec<String>>>,
    /// Caller-intent flag (set by the CLI / git sync): when true, deploying
    /// this flow must NOT delete an existing user draft at the same path.
    /// Transient — never persisted.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub skip_draft_deletion: Option<bool>,
}

impl NewFlow {
    pub fn parse_flow_value(&self) -> anyhow::Result<FlowValue> {
        serde_json::from_str(self.value.get())
            .map_err(|e| anyhow::anyhow!("Failed to parse flow value: {}", e))
    }
}

/// Body for updating an existing flow. Mirrors `NewFlow`, but `path` is optional: the
/// flow to update is identified by the URL, so the body only needs `path` to rename it.
/// This matches the `EditVariable` / `EditResource` / `EditApp` convention and lets a
/// caller update in place without restating the path.
#[derive(Debug, Deserialize)]
pub struct EditFlow {
    #[serde(default)]
    pub path: Option<String>,
    pub summary: String,
    pub description: Option<String>,
    #[serde(deserialize_with = "validate_flow_value")]
    pub value: Box<RawValue>,
    pub schema: Option<Schema>,
    pub tag: Option<String>,
    pub dedicated_worker: Option<bool>,
    pub timeout: Option<i32>,
    pub deployment_message: Option<String>,
    pub visible_to_runner_only: Option<bool>,
    pub on_behalf_of_email: Option<String>,
    pub on_behalf_of: Option<String>,
    pub preserve_on_behalf_of: Option<bool>,
    pub ws_error_handler_muted: Option<bool>,
    #[serde(default)]
    pub labels: Option<Vec<String>>,
    #[serde(
        default,
        deserialize_with = "crate::more_serde::double_option",
        skip_serializing_if = "Option::is_none"
    )]
    pub job_token_scopes: Option<Option<Vec<String>>>,
    #[serde(default)]
    pub skip_draft_deletion: Option<bool>,
}

impl EditFlow {
    /// Resolve into a `NewFlow`, defaulting the target path to `current_path` (the flow's
    /// URL path) when the body omits it. A body `path` that differs renames the flow.
    pub fn into_new_flow(self, current_path: &str) -> NewFlow {
        NewFlow {
            path: self.path.unwrap_or_else(|| current_path.to_string()),
            summary: self.summary,
            description: self.description,
            value: self.value,
            schema: self.schema,
            tag: self.tag,
            dedicated_worker: self.dedicated_worker,
            timeout: self.timeout,
            deployment_message: self.deployment_message,
            visible_to_runner_only: self.visible_to_runner_only,
            on_behalf_of_email: self.on_behalf_of_email,
            on_behalf_of: self.on_behalf_of,
            preserve_on_behalf_of: self.preserve_on_behalf_of,
            ws_error_handler_muted: self.ws_error_handler_muted,
            labels: self.labels,
            job_token_scopes: self.job_token_scopes,
            skip_draft_deletion: self.skip_draft_deletion,
        }
    }
}

fn validate_retry(retry: &Retry, module_id: &str) -> anyhow::Result<()> {
    if retry.exponential.attempts > 0 && retry.exponential.seconds == 0 {
        return Err(anyhow::anyhow!(
            "Module '{}': Exponential backoff base (seconds) must be greater than 0. A base of 0 would cause immediate retries.",
            module_id
        ));
    }
    Ok(())
}

/// Script/sub-flow step references must be workspace paths (`u/`, `f/`, `g/`) or a hub
/// reference (`hub/`). Empty is tolerated for intermediate/incomplete steps. This keeps
/// absolute or local filesystem paths (e.g. `/tmp/.../ops/scripts/...` baked in by a
/// `wmill sync push` from a feature-branch checkout) out of stored flows (#9751). Refuses a
/// leading `/`, which `RunnableRef` tolerates, so stored paths keep the canonical spelling; it
/// is not a substitute for the parse, which refuses some paths this accepts.
fn is_workspace_runnable_path(path: &str) -> bool {
    path.is_empty()
        || path.starts_with("u/")
        || path.starts_with("f/")
        || path.starts_with("g/")
        || path.starts_with("hub/")
}

fn validate_flow_value<'de, D>(deserializer: D) -> Result<Box<RawValue>, D::Error>
where
    D: Deserializer<'de>,
{
    let raw_value = Box::<RawValue>::deserialize(deserializer)?;

    let flow_value: FlowValue = serde_json::from_str(raw_value.get())
        .map_err(|e| serde::de::Error::custom(format!("Invalid flow value: {}", e)))?;

    let mut validate_module = |module: &FlowModule| -> anyhow::Result<()> {
        if let Some(ref retry) = module.retry {
            validate_retry(retry, &module.id)?;
        }
        if let Ok(FlowModuleValue::Script { path, .. } | FlowModuleValue::Flow { path, .. }) =
            module.get_value()
        {
            if !is_workspace_runnable_path(&path) {
                return Err(anyhow::anyhow!(
                    "step '{}' references '{}', which is not a workspace path (expected u/, \
                     f/, g/ or hub/). Absolute or local filesystem paths are not allowed in \
                     flow steps.",
                    module.id,
                    path
                ));
            }
        }
        Ok(())
    };

    // The API is the authoritative guard (it can be called directly, bypassing the CLI), so
    // it must cover every step that resolves a path: the main modules AND the failure /
    // preprocessor modules (which can themselves be sub-flows/loops/branches).
    let extra_modules: Vec<FlowModule> = flow_value
        .failure_module
        .iter()
        .chain(flow_value.preprocessor_module.iter())
        .map(|m| (**m).clone())
        .collect();
    FlowModule::traverse_modules(&flow_value.modules, &mut validate_module)
        .and_then(|()| FlowModule::traverse_modules(&extra_modules, &mut validate_module))
        .map_err(|e| serde::de::Error::custom(e.to_string()))?;

    Ok(raw_value)
}

/// The deepest nesting of JSON objects and arrays a flow value may have. Steps are kept as raw
/// JSON and parsed again at each level by whatever walks the tree, so the parser's own recursion
/// limit never sees how deep they go, and each level holds a copy of everything under it. A step
/// nested in a loop, branch or AI agent tool adds 3 to 5 levels.
pub const MAX_FLOW_VALUE_DEPTH: usize = 128;

/// [`MAX_FLOW_VALUE_DEPTH`], raised or lowered by `FLOW_MAX_VALUE_DEPTH`.
pub fn max_flow_value_depth() -> usize {
    static LIMIT: std::sync::OnceLock<usize> = std::sync::OnceLock::new();
    *LIMIT.get_or_init(|| {
        std::env::var("FLOW_MAX_VALUE_DEPTH")
            .ok()
            .and_then(|v| v.trim().parse().ok())
            .unwrap_or(MAX_FLOW_VALUE_DEPTH)
    })
}

/// The most bytes walking a flow value may decode, counting each byte once per object or
/// array it sits in: an upper bound on what parsing it again at each level copies and holds.
/// Flows in the repository examples and fixtures weigh at most 6.5 times their length, so this
/// takes a flow up to the 200 MB request limit at 5 times its length.
pub const MAX_FLOW_VALUE_WEIGHTED_BYTES: u64 = 1 << 30;

/// [`MAX_FLOW_VALUE_WEIGHTED_BYTES`], raised or lowered by `FLOW_MAX_VALUE_WEIGHTED_BYTES`.
pub fn max_flow_value_weighted_bytes() -> u64 {
    static LIMIT: std::sync::OnceLock<u64> = std::sync::OnceLock::new();
    *LIMIT.get_or_init(|| {
        std::env::var("FLOW_MAX_VALUE_WEIGHTED_BYTES")
            .ok()
            .and_then(|v| v.trim().parse().ok())
            .unwrap_or(MAX_FLOW_VALUE_WEIGHTED_BYTES)
    })
}

/// The deepest nesting of objects and arrays in `json`, which must be valid JSON, and its
/// length with each byte counted once per object or array it sits in.
fn json_nesting(json: &str) -> (usize, u64) {
    let (mut depth, mut deepest, mut weighted) = (0usize, 0usize, 0u64);
    let (mut in_string, mut escaped) = (false, false);
    for b in json.bytes() {
        weighted += depth as u64;
        if in_string {
            if escaped {
                escaped = false;
            } else if b == b'\\' {
                escaped = true;
            } else if b == b'"' {
                in_string = false;
            }
            continue;
        }
        match b {
            b'"' => in_string = true,
            b'{' | b'[' => {
                depth += 1;
                deepest = deepest.max(depth);
            }
            b'}' | b']' => depth = depth.saturating_sub(1),
            _ => {}
        }
    }
    (deepest, weighted)
}

// Every flow value read from a caller, the database or a job goes through this, before anything
// walks its steps.
impl<'de> Deserialize<'de> for FlowValue {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let raw = Box::<RawValue>::deserialize(deserializer)?;
        let (depth, weighted) = json_nesting(raw.get());
        let limit = max_flow_value_depth();
        if depth > limit {
            tracing::warn!(
                "refused a flow value nesting {depth} levels, over FLOW_MAX_VALUE_DEPTH ({limit})"
            );
            return Err(serde::de::Error::custom(format!(
                "the flow value nests {depth} levels of objects and arrays, over the limit of \
                 {limit} (each step inside a loop, branch or AI agent tool adds 3 to 5 levels)"
            )));
        }
        let limit = max_flow_value_weighted_bytes();
        if weighted > limit {
            tracing::warn!(
                "refused a flow value of {} bytes weighing {weighted} bytes, over \
                 FLOW_MAX_VALUE_WEIGHTED_BYTES ({limit})",
                raw.get().len()
            );
            return Err(serde::de::Error::custom(format!(
                "the flow value is too large to read: its {} bytes, counted once for each \
                 object or array they are in, come to {weighted}, over the limit of {limit}. \
                 Move large inline content into scripts, or flatten nested steps",
                raw.get().len()
            )));
        }
        FlowValue::deserialize(&mut serde_json::Deserializer::from_str(raw.get()))
            .map_err(serde::de::Error::custom)
    }
}

impl Serialize for FlowValue {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        FlowValue::serialize(self, serializer)
    }
}

#[derive(Deserialize, Serialize, Debug, Clone, Default)]
#[serde(remote = "Self")]
pub struct FlowValue {
    pub modules: Vec<FlowModule>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(default)]
    pub failure_module: Option<Box<FlowModule>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(default)]
    pub preprocessor_module: Option<Box<FlowModule>>,
    #[serde(default)]
    #[serde(skip_serializing_if = "is_default")]
    pub same_worker: bool,
    // When the flow runs on a custom worker tag, by default that tag is propagated to
    // (and overrides) every step, script and nested sub-flow. Set this to true to instead
    // let steps that declare their own non-empty tag run on it; steps without their own tag
    // still inherit the flow's tag. A subflow without a tag of its own runs on the flow's tag and
    // follows this setting too. Defaults to false to preserve the historical behavior.
    #[serde(default)]
    #[serde(skip_serializing_if = "is_default")]
    pub preserve_step_tags: bool,
    #[serde(flatten)]
    pub concurrency_settings: ConcurrencySettings,
    #[serde(flatten)]
    pub debouncing_settings: DebouncingSettings,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub skip_expr: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cache_ttl: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cache_ignore_s3_path: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub early_return: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    // Priority at the flow level
    pub priority: Option<i16>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub chat_input_enabled: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub flow_env: Option<HashMap<String, Box<RawValue>>>,
    #[serde(skip_serializing, default)]
    pub delete_after_use: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub delete_after_secs: Option<i32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub timeout: Option<i32>,
}

impl FlowValue {
    pub fn get_flow_module_at_step(&self, step: Step) -> anyhow::Result<&FlowModule> {
        use anyhow::Context;
        let flow_module = match step {
            Step::PreprocessorStep => self
                .preprocessor_module
                .as_deref()
                .with_context(|| format!("no preprocessor module")),
            Step::Step { idx, .. } => self
                .modules
                .get(idx)
                .with_context(|| format!("no module found at index: {idx}")),
            Step::FailureStep => self
                .failure_module
                .as_deref()
                .with_context(|| format!("no failure module")),
        };

        flow_module
    }

    pub fn traverse_leafs<C: FnMut(&FlowModuleValue, &String) -> anyhow::Result<()>>(
        modules: Vec<&FlowModule>,
        cb: &mut C,
    ) -> anyhow::Result<()> {
        use FlowModuleValue::*;
        for module in modules {
            match serde_json::from_str::<FlowModuleValue>(module.value.get())? {
                s @ (Script { .. }
                | RawScript { .. }
                | Flow { .. }
                | FlowScript { .. }
                | Identity) => cb(&s, &module.id)?,
                // Runs no script of its own.
                AIDecision { .. } => {}
                ForloopFlow { modules, .. } | WhileloopFlow { modules, .. } => {
                    Self::traverse_leafs(modules.iter().collect(), cb)?
                }
                AIAgent { tools, .. } => {
                    for tool in tools {
                        match &tool.value {
                            ToolValue::FlowModule(module_value) => cb(module_value, &tool.id)?,
                            ToolValue::Mcp(_)
                            | ToolValue::Websearch(_)
                            | ToolValue::Question(_) => {}
                        }
                    }
                }
                BranchOne { default, branches, .. } => {
                    Self::traverse_leafs(default.iter().collect(), cb)?;
                    for branch in branches {
                        Self::traverse_leafs(branch.modules.iter().collect(), cb)?;
                    }
                }
                BranchAll { branches, .. } => {
                    for branch in branches {
                        Self::traverse_leafs(branch.modules.iter().collect(), cb)?;
                    }
                }
                TryCatch { try_modules, catch, .. } => {
                    Self::traverse_leafs(try_modules.iter().chain(&catch).collect(), cb)?;
                }
            }
        }
        Ok(())
    }
}

#[derive(Debug, Copy, Clone)]
pub enum Step {
    Step { idx: usize, len: usize },
    PreprocessorStep,
    FailureStep,
}

impl Step {
    pub fn from_i32_and_len(step: i32, len: usize) -> Self {
        if step < 0 {
            Step::PreprocessorStep
        } else if (step as usize) < len {
            Step::Step { idx: step as usize, len }
        } else {
            Step::FailureStep
        }
    }

    pub fn get_step_index(&self) -> Option<usize> {
        match self {
            Step::Step { idx, .. } => Some(*idx),
            _ => None,
        }
    }

    pub fn is_index_step(&self) -> bool {
        matches!(self, Step::Step { .. })
    }

    pub fn is_preprocessor_step(&self) -> bool {
        matches!(self, Step::PreprocessorStep)
    }

    pub fn is_failure_step(&self) -> bool {
        matches!(self, Step::FailureStep)
    }

    pub fn is_last_step(&self) -> bool {
        matches!(self, Step::Step { idx, len } if *idx == len - 1)
    }
}

#[derive(Default, Deserialize, Serialize, Debug, Clone)]
pub struct StopAfterIf {
    pub expr: String,
    pub skip_if_stopped: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error_message: Option<String>,
    /// When stopping with an error (`error_message` set), embed the stopping
    /// step's own result inside the raised error object (as `error.result`)
    /// instead of discarding it. The top-level result stays `{ "error": .. }`.
    #[serde(default, skip_serializing_if = "is_false")]
    pub error_include_result: bool,
}

#[derive(Deserialize, Serialize, Debug, Clone, Default, PartialEq)]
pub struct RetryIf {
    pub expr: String,
}

#[derive(Deserialize, Serialize, Debug, Clone, Default, PartialEq)]
#[serde(default)]
pub struct Retry {
    #[serde(skip_serializing_if = "is_default")]
    pub constant: ConstantDelay,
    #[serde(skip_serializing_if = "is_default")]
    pub exponential: ExponentialDelay,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub retry_if: Option<RetryIf>,
}

impl Retry {
    pub fn interval(&self, previous_attempts: u32, silent: bool) -> Option<Duration> {
        let Self { constant, exponential, .. } = self;

        if previous_attempts < constant.attempts {
            Some(Duration::from_secs(constant.seconds as u64))
        } else if previous_attempts - constant.attempts < exponential.attempts {
            let exp = previous_attempts.saturating_add(1) as u32;
            let mut secs = exponential.multiplier * exponential.seconds.saturating_pow(exp);
            if let Some(random_factor) = exponential.random_factor {
                if random_factor > 0 {
                    let random_component =
                        rand::rng().random_range(0..(std::cmp::min(random_factor, 100) as u16));
                    secs = match rand::rng().random_bool(1.0 / 2.0) {
                        true => secs.saturating_add(secs * random_component / 100),
                        false => secs.saturating_sub(secs * random_component / 100),
                    };
                }
            }
            if !silent {
                tracing::warn!("Rescheduling job in {} seconds due to failure", secs);
            }
            Some(Duration::from_secs(secs as u64))
        } else {
            None
        }
    }

    pub fn has_attempts(&self) -> bool {
        self.constant.attempts != 0 || self.exponential.attempts != 0
    }

    pub fn max_attempts(&self) -> u32 {
        self.constant
            .attempts
            .saturating_add(self.exponential.attempts)
    }

    pub fn max_interval(&self) -> Option<Duration> {
        self.max_attempts()
            .checked_sub(1)
            .and_then(|p| self.interval(p, true))
    }
}

#[derive(Deserialize, Serialize, Debug, Clone, Default, PartialEq)]
#[serde(default)]
pub struct ConstantDelay {
    pub attempts: u32,
    pub seconds: u16,
}

/// multiplier * seconds ^ failures (+/- jitter of the previous value, if any)
#[derive(Deserialize, Serialize, Debug, Clone, PartialEq)]
#[serde(default)]
pub struct ExponentialDelay {
    pub attempts: u32,
    #[serde(deserialize_with = "deserialize_multiplier")]
    pub multiplier: u16,
    pub seconds: u16,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub random_factor: Option<i8>,
}

/// Accepts exactly the integers `u16` does: older workers parse the stored retry as `u16`, so
/// even `1.0` must stay refused. Only the error is reworded.
fn deserialize_multiplier<'de, D: Deserializer<'de>>(deserializer: D) -> Result<u16, D::Error> {
    struct Multiplier;
    impl<'de> serde::de::Visitor<'de> for Multiplier {
        type Value = u16;
        fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
            f.write_str("a whole number from 0 to 65535")
        }
        fn visit_u64<E: serde::de::Error>(self, v: u64) -> Result<u16, E> {
            u16::try_from(v).map_err(|_| E::custom(multiplier_error(v)))
        }
        fn visit_i64<E: serde::de::Error>(self, v: i64) -> Result<u16, E> {
            u16::try_from(v).map_err(|_| E::custom(multiplier_error(v)))
        }
        fn visit_f64<E: serde::de::Error>(self, v: f64) -> Result<u16, E> {
            Err(E::custom(multiplier_error(v)))
        }
    }
    deserializer.deserialize_any(Multiplier)
}

fn multiplier_error(got: impl std::fmt::Display) -> String {
    format!(
        "exponential retry multiplier must be a whole number from 0 to 65535, got {got}. \
         The delay before retry n is multiplier * seconds^n: the multiplier scales every delay, \
         seconds sets how fast they grow"
    )
}

impl Default for ExponentialDelay {
    fn default() -> Self {
        Self { attempts: 0, multiplier: 1, seconds: 0, random_factor: None }
    }
}

#[derive(Deserialize, Serialize, Debug, Clone)]
pub struct Suspend {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub required_events: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub timeout: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub resume_form: Option<serde_json::Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub user_auth_required: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub user_groups_required: Option<InputTransform>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub self_approval_disabled: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hide_cancel: Option<bool>,
    #[serde(skip_serializing_if = "false_or_empty")]
    pub continue_on_disapprove_timeout: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub skin: Option<ApprovalSkin>,
    /// Lists the waiting step on its approvers' Home. Off unless set: an approval announced
    /// elsewhere (a resume link sent to a chat) would otherwise sit there unanswered.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub show_on_home: Option<bool>,
}

/// How an approval request is presented, on the approval page and in Slack/Teams messages.
#[derive(Deserialize, Serialize, Debug, Clone, Copy, PartialEq, Eq, Default)]
#[serde(rename_all = "lowercase")]
pub enum ApprovalSkin {
    Minimal,
    /// A skin this server does not know renders as the detailed one rather than failing to
    /// deserialize the whole flow, so a flow authored against a newer version still runs.
    #[default]
    #[serde(other)]
    Detailed,
}

fn false_or_empty(v: &Option<bool>) -> bool {
    v.is_none() || v.as_ref().is_some_and(|x| !x)
}

#[derive(Deserialize, Serialize, Debug, Clone)]
pub struct Mock {
    pub enabled: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub return_value: Option<serde_json::Value>,
    /// Absent means every run, which is what a mock meant before the key existed.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub preview_only: bool,
}

#[derive(Deserialize, Serialize, Debug, Clone, Default)]
pub struct FlowModule {
    #[serde(default = "default_id")]
    pub id: String,
    pub value: Box<RawValue>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub stop_after_if: Option<StopAfterIf>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub stop_after_all_iters_if: Option<StopAfterIf>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub summary: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub suspend: Option<Suspend>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mock: Option<Mock>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub retry: Option<Retry>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sleep: Option<InputTransform>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cache_ttl: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cache_ignore_s3_path: Option<bool>,
    #[serde(
        default,
        deserialize_with = "raw_value_to_input_transform::<_, i32>",
        skip_serializing_if = "Option::is_none"
    )]
    pub timeout: Option<InputTransform>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub priority: Option<i16>,
    #[serde(skip_serializing, default)]
    pub delete_after_use: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub delete_after_secs: Option<i32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub continue_on_error: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub skip_if: Option<SkipIf>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub apply_preprocessor: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pass_flow_input_directly: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub debouncing: Option<DebouncingSettings>,
    /// Caps the token of the jobs this step runs, on top of the flow's own restriction.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub job_token_scopes: Option<Vec<String>>,
}

#[derive(Deserialize, Serialize, Debug, Clone)]
pub struct SkipIf {
    pub expr: String,
}

#[derive(Deserialize)]
pub struct FlowModuleValueWithParallel {
    #[serde(rename = "type")]
    pub type_: String,
    pub parallel: Option<bool>,
    #[serde(
        default,
        deserialize_with = "raw_value_to_input_transform::<_, u16>",
        skip_serializing_if = "Option::is_none"
    )]
    pub parallelism: Option<InputTransform>,
}

#[derive(Deserialize)]
pub struct FlowModuleValueWithSkipFailures {
    pub skip_failures: Option<bool>,
    pub max_iterations: Option<u32>,
    pub max_duration_secs: Option<u32>,
    pub parallel: Option<bool>,
    #[serde(
        default,
        deserialize_with = "raw_value_to_input_transform::<_, u16>",
        skip_serializing_if = "Option::is_none"
    )]
    pub parallelism: Option<InputTransform>,
}

#[derive(Deserialize)]
pub struct BranchWithSkipFailures {
    pub skip_failure: Option<bool>,
}

#[derive(Deserialize)]
pub struct FlowModuleWithBranches {
    pub branches: Vec<BranchWithSkipFailures>,
}

impl FlowModule {
    pub fn id_append(&mut self, s: &str) {
        self.id = format!("{}-{}", self.id, s);
    }
    pub fn get_value(&self) -> anyhow::Result<FlowModuleValue> {
        serde_json::from_str::<FlowModuleValue>(self.value.get())
            .map_err(|e| anyhow::anyhow!("{}", e))
    }

    pub fn get_value_with_skip_failures(&self) -> anyhow::Result<FlowModuleValueWithSkipFailures> {
        serde_json::from_str::<FlowModuleValueWithSkipFailures>(self.value.get())
            .map_err(|e| anyhow::anyhow!("{}", e))
    }

    pub fn get_branches_skip_failures(&self) -> anyhow::Result<FlowModuleWithBranches> {
        serde_json::from_str::<FlowModuleWithBranches>(self.value.get())
            .map_err(|e| anyhow::anyhow!("{}", e))
    }

    pub fn is_flow(&self) -> bool {
        self.get_type().is_ok_and(|x| x == "flow")
    }

    pub fn is_trycatch(&self) -> bool {
        self.get_type().is_ok_and(|x| x == "trycatch")
    }

    /// The `catch_if` of a `trycatch` step.
    pub fn catch_if(&self) -> anyhow::Result<Option<String>> {
        #[derive(Deserialize)]
        struct WithCatchIf {
            catch_if: Option<String>,
        }
        let value = serde_json::from_str::<WithCatchIf>(self.value.get())?;
        Ok(value.catch_if.filter(|e| !e.trim().is_empty()))
    }

    pub fn get_value_with_parallel(&self) -> anyhow::Result<FlowModuleValueWithParallel> {
        serde_json::from_str::<FlowModuleValueWithParallel>(self.value.get())
            .map_err(|e| anyhow::anyhow!("{}", e))
    }

    pub fn is_ai_agent(&self) -> bool {
        self.get_type().is_ok_and(|x| x == "aiagent")
    }

    pub fn is_simple(&self) -> bool {
        self.get_type()
            .is_ok_and(|x| x == "script" || x == "rawscript" || x == "flowscript")
    }

    /// Whether a between-steps-zombie step carrying this definition can be safely reused as
    /// `Success` on restart (see restart-resolution reuse). Excludes steps whose completion
    /// transition or arming carries semantics that reuse would silently skip: stop predicates
    /// (`stop_after_if` / `stop_after_all_iters_if`, which decide whether downstream steps run),
    /// `skip_if` (skipped-state and suspend arming), a `suspend` approval boundary, and `sleep`.
    pub fn allows_zombie_reuse(&self) -> bool {
        self.stop_after_if.is_none()
            && self.stop_after_all_iters_if.is_none()
            && self.skip_if.is_none()
            && self.suspend.is_none()
            && self.sleep.is_none()
    }

    pub fn get_type(&self) -> anyhow::Result<&str> {
        #[derive(Deserialize)]
        pub struct FlowModuleValueType<'a> {
            pub r#type: &'a str,
        }

        serde_json::from_str::<FlowModuleValueType>(self.value.get())
            .map_err(|e| anyhow::anyhow!("{}", e))
            .map(|x| x.r#type)
    }

    pub fn traverse_modules<C: FnMut(&FlowModule) -> anyhow::Result<()>>(
        modules: &Vec<FlowModule>,
        cb: &mut C,
    ) -> anyhow::Result<()> {
        for module in modules {
            cb(module)?;
            let module_value = module
                .get_value()
                .map_err(|e| anyhow::anyhow!("Module '{}': {}", module.id, e))?;
            Self::traverse_module_value(&module_value, cb)?;
        }
        Ok(())
    }

    fn traverse_module_value<C: FnMut(&FlowModule) -> anyhow::Result<()>>(
        module_value: &FlowModuleValue,
        cb: &mut C,
    ) -> anyhow::Result<()> {
        match module_value {
            FlowModuleValue::ForloopFlow { modules, .. }
            | FlowModuleValue::WhileloopFlow { modules, .. } => {
                Self::traverse_modules(modules, cb)?;
            }
            FlowModuleValue::BranchOne { branches, default, .. } => {
                for branch in branches {
                    Self::traverse_modules(&branch.modules, cb)?;
                }
                Self::traverse_modules(default, cb)?;
            }
            FlowModuleValue::BranchAll { branches, .. } => {
                for branch in branches {
                    Self::traverse_modules(&branch.modules, cb)?;
                }
            }
            FlowModuleValue::TryCatch { try_modules, catch, .. } => {
                Self::traverse_modules(try_modules, cb)?;
                Self::traverse_modules(catch, cb)?;
            }
            FlowModuleValue::AIAgent { tools, .. } => {
                for tool in tools {
                    let Some(tool_module) = Option::<FlowModule>::from(tool) else {
                        continue;
                    };

                    cb(&tool_module)?;
                    let tool_value = tool_module
                        .get_value()
                        .map_err(|e| anyhow::anyhow!("Tool module '{}': {}", tool_module.id, e))?;
                    Self::traverse_module_value(&tool_value, cb)?;
                }
            }
            _ => {}
        }
        Ok(())
    }
}

#[derive(Deserialize)]
pub struct UntaggedInputTransform {
    #[serde(rename = "type")]
    pub type_: String,
    pub value: Option<Box<RawValue>>,
    pub expr: Option<String>,
}

impl<'de> Deserialize<'de> for InputTransform {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        let untagged: UntaggedInputTransform = UntaggedInputTransform::deserialize(deserializer)?;

        let input_transform = TryInto::<InputTransform>::try_into(untagged)
            .map_err(|e| serde::de::Error::custom(e))?;

        Ok(input_transform)
    }
}

#[derive(Serialize, Debug, Clone)]
#[serde(
    tag = "type",
    rename_all(serialize = "lowercase", deserialize = "lowercase")
)]
pub enum InputTransform {
    Static {
        #[serde(default = "default_null")]
        value: Box<RawValue>,
    },
    Javascript {
        #[serde(default = "default_empty_string")]
        expr: String,
    },
    Ai,
}

impl InputTransform {
    pub fn new_static_value(value: Box<RawValue>) -> InputTransform {
        InputTransform::Static { value }
    }

    pub fn new_javascript_expr(expr: &str) -> InputTransform {
        InputTransform::Javascript { expr: expr.to_owned() }
    }

    /// Whether this transform fills its input. On an agent tool, an input it does not fill is
    /// left to the model, which sees only those.
    pub fn is_completed(&self) -> bool {
        match self {
            InputTransform::Static { value } => {
                let val = value.get().trim();
                !val.is_empty() && val != "null"
            }
            InputTransform::Javascript { expr } => !expr.trim().is_empty(),
            InputTransform::Ai => false,
        }
    }
}

impl TryFrom<UntaggedInputTransform> for InputTransform {
    type Error = anyhow::Error;
    fn try_from(value: UntaggedInputTransform) -> Result<Self, Self::Error> {
        let input_transform = match value.type_.as_str() {
            "static" => InputTransform::new_static_value(value.value.unwrap_or_else(default_null)),
            "javascript" => InputTransform::new_javascript_expr(&value.expr.unwrap_or_default()),
            "ai" => InputTransform::Ai,
            other => {
                return Err(anyhow::anyhow!(
                    "got value: {other} for field `type`, expected value: `static` or `javascript`"
                ))
            }
        };

        Ok(input_transform)
    }
}

#[derive(Deserialize)]
#[serde(untagged)]
enum RawValueOrFormatted<T> {
    RawValue(T),
    Formatted { r#type: String, value: Option<T>, expr: Option<String> },
}

fn raw_value_to_input_transform<'de, D, T>(
    deserializer: D,
) -> Result<Option<InputTransform>, D::Error>
where
    D: Deserializer<'de>,
    T: DeserializeOwned + Serialize,
{
    let val = Option::<RawValueOrFormatted<T>>::deserialize(deserializer)?;
    let input_tranform = match val {
        Some(RawValueOrFormatted::RawValue(v)) => {
            Some(InputTransform::new_static_value(to_raw_value(&v)))
        }
        Some(RawValueOrFormatted::Formatted { r#type, expr, value }) => {
            let untaged_input_transform = UntaggedInputTransform {
                type_: r#type,
                expr,
                value: value.map(|val| to_raw_value(&val)),
            };
            let input_transform = TryInto::<InputTransform>::try_into(untaged_input_transform)
                .map_err(|e| serde::de::Error::custom(e))?;
            Some(input_transform)
        }
        _ => None,
    };
    Ok(input_tranform)
}

/// Id in the `flow_node` table.
#[derive(Serialize, Deserialize, Debug, Copy, Clone, Hash, Eq, PartialEq)]
#[serde(transparent)]
pub struct FlowNodeId(pub i64);

#[derive(Serialize, Deserialize, Debug, Clone)]
pub struct Branch {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub summary: Option<String>,
    #[serde(default = "default_empty_string")]
    pub expr: String,
    pub modules: Vec<FlowModule>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub modules_node: Option<FlowNodeId>,
    // The worker reads an absent skip_failure as false (BranchWithSkipFailures),
    // so a round-trip through this struct must not turn it into true.
    #[serde(default)]
    pub skip_failure: bool,
    #[serde(default = "default_true")]
    pub parallel: bool,
}

// Tool types for AI Agent
#[derive(Serialize, Debug, Clone, Deserialize)]
pub struct AgentTool {
    pub id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub summary: Option<String>,
    /// Free-text description given to the AI to decide when and how to call this tool.
    /// Overrides the description auto-derived from the underlying runnable.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    /// Caps the token of this tool's jobs, on top of the agent step's own restriction.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub job_token_scopes: Option<Vec<String>>,
    /// A person approves each call before it runs; the agent waits without holding a worker.
    /// Flow module and MCP tools only.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub requires_approval: bool,
    /// The agent is answered as soon as the tool's job starts, and gets its result in a later
    /// message once it finishes. Only a flow module tool can run in the background.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub background: bool,
    /// With `background` unset, the agent waits this many seconds for the tool's job, then is
    /// answered as for a background tool. Flow module tools only.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub background_after_secs: Option<u32>,
    pub value: ToolValue,
}

impl AgentTool {
    /// Fold a `FlowModule` that went through dependency locking back into the tool it came from.
    /// `description` has no `FlowModule` counterpart, so it must be carried over from the
    /// existing tool: rebuilding an `AgentTool` from the module alone drops it on every deploy.
    pub fn update_from_module(&mut self, flow_module: FlowModule) {
        let module_value = serde_json::from_str::<FlowModuleValue>(flow_module.value.get())
            .unwrap_or(FlowModuleValue::Identity);

        self.id = flow_module.id;
        self.summary = flow_module.summary;
        self.job_token_scopes = flow_module.job_token_scopes;
        self.value = ToolValue::FlowModule(module_value);
    }
}

// Convert AgentTool -> FlowModule (only for FlowModule type tools)
impl From<&AgentTool> for Option<FlowModule> {
    fn from(tool: &AgentTool) -> Self {
        match &tool.value {
            ToolValue::FlowModule(module_value) => Some(FlowModule {
                id: tool.id.clone(),
                value: to_raw_value(module_value),
                summary: tool.summary.clone(),
                job_token_scopes: tool.job_token_scopes.clone(),
                ..Default::default()
            }),
            ToolValue::Mcp(_) | ToolValue::Websearch(_) | ToolValue::Question(_) => None,
        }
    }
}

#[derive(Serialize, Debug, Clone)]
#[serde(tag = "tool_type", rename_all = "lowercase")]
pub enum ToolValue {
    FlowModule(FlowModuleValue),
    Mcp(McpToolValue),
    Websearch(WebsearchToolValue),
    Question(QuestionToolValue),
}

// Custom deserializer for backward compatibility with old flows
impl<'de> Deserialize<'de> for ToolValue {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        use serde::de::Error;

        let content = serde_json::Value::deserialize(deserializer)?;

        #[derive(Deserialize)]
        #[serde(tag = "tool_type", rename_all = "lowercase")]
        enum TaggedToolValue {
            FlowModule(FlowModuleValue),
            Mcp(McpToolValue),
            Websearch(WebsearchToolValue),
            Question(QuestionToolValue),
        }

        if let Ok(tagged) = TaggedToolValue::deserialize(&content) {
            return Ok(match tagged {
                TaggedToolValue::FlowModule(v) => ToolValue::FlowModule(v),
                TaggedToolValue::Mcp(v) => ToolValue::Mcp(v),
                TaggedToolValue::Websearch(v) => ToolValue::Websearch(v),
                TaggedToolValue::Question(v) => ToolValue::Question(v),
            });
        }

        FlowModuleValue::deserialize(&content)
            .map(ToolValue::FlowModule)
            .map_err(|_| {
                D::Error::custom(
                    "expected ToolValue with tool_type field or legacy FlowModuleValue",
                )
            })
    }
}

#[derive(Serialize, Deserialize, Debug, Clone)]
pub struct McpToolValue {
    pub resource_path: String,
    #[serde(default)]
    pub include_tools: Vec<String>,
    #[serde(default)]
    pub exclude_tools: Vec<String>,
    /// The agent step input each run passes its own MCP resource in, so every caller acts with
    /// their own credentials. `resource_path` then only names the tool and lists its tools in the
    /// editor: the run never reads it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub input: Option<String>,
    /// Who serves `resource_path`'s server, as the frontend's `providerKey` names it, so the chat
    /// can offer each caller their own servers of that provider. Unused by the run.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider: Option<String>,
}

#[derive(Serialize, Deserialize, Debug, Clone, Default)]
pub struct WebsearchToolValue {}

/// Lets the agent stop and wait for a person to answer a question it asks.
#[derive(Serialize, Deserialize, Debug, Clone, Default)]
pub struct QuestionToolValue {
    /// Seconds to wait for an answer before the question is reported to the model as timed out.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub timeout: Option<u32>,
}

fn is_none_or_empty_vec<T>(expr: &Option<Vec<T>>) -> bool {
    expr.is_none() || expr.as_ref().unwrap().is_empty()
}

#[derive(Serialize, Debug, Clone)]
#[serde(
    tag = "type",
    rename_all(serialize = "lowercase", deserialize = "lowercase")
)]
pub enum FlowModuleValue {
    Script {
        #[serde(default)]
        #[serde(alias = "input_transform")]
        input_transforms: HashMap<String, InputTransform>,
        path: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        hash: Option<ScriptHash>,
        #[serde(skip_serializing_if = "Option::is_none")]
        tag_override: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        is_trigger: Option<bool>,
        #[serde(skip_serializing_if = "Option::is_none")]
        pass_flow_input_directly: Option<bool>,
    },
    Flow {
        #[serde(default)]
        #[serde(alias = "input_transform")]
        input_transforms: HashMap<String, InputTransform>,
        path: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        tag_override: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        pass_flow_input_directly: Option<bool>,
    },
    ForloopFlow {
        iterator: InputTransform,
        modules: Vec<FlowModule>,
        #[serde(skip_serializing_if = "Option::is_none")]
        modules_node: Option<FlowNodeId>,
        #[serde(default = "default_true")]
        skip_failures: bool,
        parallel: bool,
        #[serde(skip_serializing_if = "Option::is_none")]
        parallelism: Option<InputTransform>,
        #[serde(skip_serializing_if = "Option::is_none")]
        squash: Option<bool>,
        /// Evaluated once per iteration, with `flow_input.iter` set, into the text the run
        /// viewers show for that iteration. Never fails the iteration.
        #[serde(skip_serializing_if = "Option::is_none")]
        iteration_label: Option<InputTransform>,
        /// With `skip_failures`, the loop fails as soon as this many iterations have failed.
        #[serde(skip_serializing_if = "Option::is_none")]
        failure_threshold: Option<InputTransform>,
    },
    WhileloopFlow {
        modules: Vec<FlowModule>,
        #[serde(skip_serializing_if = "Option::is_none")]
        modules_node: Option<FlowNodeId>,
        #[serde(default = "default_false")]
        skip_failures: bool,
        #[serde(skip_serializing_if = "Option::is_none")]
        squash: Option<bool>,
        #[serde(skip_serializing_if = "Option::is_none")]
        max_iterations: Option<u32>,
        #[serde(skip_serializing_if = "Option::is_none")]
        max_duration_secs: Option<u32>,
        /// With `skip_failures`, the loop fails as soon as this many iterations have failed.
        #[serde(skip_serializing_if = "Option::is_none")]
        failure_threshold: Option<InputTransform>,
    },
    BranchOne {
        branches: Vec<Branch>,
        default: Vec<FlowModule>,
        #[serde(skip_serializing_if = "Option::is_none")]
        default_node: Option<FlowNodeId>,
    },
    BranchAll {
        branches: Vec<Branch>,
        #[serde(default = "default_true")]
        parallel: bool,
        #[serde(skip_serializing_if = "Option::is_none")]
        parallelism: Option<InputTransform>,
    },
    /// Runs `try_modules`, and `catch` when they fail with an error `catch_if` accepts (any
    /// error when unset). Neither side inherits the flow's failure module: an error that is not
    /// caught, or raised by `catch`, reaches it once, as this step's own failure.
    TryCatch {
        #[serde(rename = "try")]
        try_modules: Vec<FlowModule>,
        #[serde(skip_serializing_if = "Option::is_none")]
        try_node: Option<FlowNodeId>,
        catch: Vec<FlowModule>,
        #[serde(skip_serializing_if = "Option::is_none")]
        catch_node: Option<FlowNodeId>,
        #[serde(skip_serializing_if = "is_none_or_empty")]
        catch_if: Option<String>,
    },
    RawScript {
        #[serde(default)]
        #[serde(alias = "input_transform", serialize_with = "ordered_map")]
        input_transforms: HashMap<String, InputTransform>,
        content: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        lock: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        path: Option<String>,
        #[serde(skip_serializing_if = "is_none_or_empty")]
        tag: Option<String>,
        language: ScriptLang,
        #[serde(flatten)]
        concurrency_settings: ConcurrencySettingsWithCustom,
        #[serde(skip_serializing_if = "Option::is_none")]
        is_trigger: Option<bool>,
        #[serde(skip_serializing_if = "is_none_or_empty_vec")]
        assets: Option<Vec<AssetWithAltAccessType>>,
    },
    Identity,
    FlowScript {
        #[serde(default)]
        #[serde(alias = "input_transform", serialize_with = "ordered_map")]
        input_transforms: HashMap<String, InputTransform>,
        id: FlowNodeId,
        #[serde(skip_serializing_if = "is_none_or_empty")]
        tag: Option<String>,
        language: ScriptLang,
        #[serde(flatten)]
        concurrency_settings: ConcurrencySettingsWithCustom,
        #[serde(skip_serializing_if = "Option::is_none")]
        is_trigger: Option<bool>,
        #[serde(skip_serializing_if = "is_none_or_empty_vec")]
        assets: Option<Vec<AssetWithAltAccessType>>,
    },
    AIAgent {
        input_transforms: HashMap<String, InputTransform>,
        tools: Vec<AgentTool>,
        #[serde(skip_serializing_if = "is_none_or_empty")]
        tag: Option<String>,
        #[serde(default, skip_serializing_if = "is_false")]
        omit_output_from_conversation: bool,
        /// When set, the agent brain config (provider/model/system prompt/etc.) and tools are
        /// resolved at runtime from this `ai_agent` resource path (hybrid linking). The module's
        /// `input_transforms` then only carry the flow-local inputs: user_message,
        /// user_attachments, enabled_tools and the history inputs memory_id and previous_messages.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        agent: Option<String>,
        /// Binds an agent's tools to *this* flow's context, keyed by tool id then input key, without
        /// mutating the shared resource. Overlaid onto the tools' `input_transforms` at runtime,
        /// `agent` set or not: a step forked for editing keeps these until saved back or unlinked.
        #[serde(default, skip_serializing_if = "HashMap::is_empty")]
        tool_inputs: HashMap<String, HashMap<String, InputTransform>>,
    },
    /// One call to a decision model (such as TypeSafe's Jev) answering the typed `questions` of its
    /// `input_transforms` about a `state`. A flow branches on the answers with a `BranchOne`.
    AIDecision {
        input_transforms: HashMap<String, InputTransform>,
        #[serde(skip_serializing_if = "is_none_or_empty")]
        tag: Option<String>,
    },
}

fn is_none_or_empty(expr: &Option<String>) -> bool {
    expr.is_none() || expr.as_ref().unwrap().is_empty()
}

#[derive(Deserialize)]
struct UntaggedFlowModuleValue {
    #[serde(rename = "type")]
    type_: String,
    #[serde(alias = "input_transform")]
    input_transforms: Option<HashMap<String, InputTransform>>,
    path: Option<String>,
    hash: Option<ScriptHash>,
    tag_override: Option<String>,
    iterator: Option<InputTransform>,
    modules: Option<Vec<FlowModule>>,
    skip_failures: Option<bool>,
    parallel: Option<bool>,
    #[serde(default, deserialize_with = "raw_value_to_input_transform::<_, u16>")]
    parallelism: Option<InputTransform>,
    branches: Option<Vec<Branch>>,
    default: Option<Vec<FlowModule>>,
    content: Option<String>,
    lock: Option<String>,
    tag: Option<String>,
    language: Option<ScriptLang>,
    is_trigger: Option<bool>,
    id: Option<FlowNodeId>,
    default_node: Option<FlowNodeId>,
    modules_node: Option<FlowNodeId>,
    #[serde(rename = "try")]
    try_modules: Option<Vec<FlowModule>>,
    try_node: Option<FlowNodeId>,
    catch: Option<Vec<FlowModule>>,
    catch_node: Option<FlowNodeId>,
    catch_if: Option<String>,
    assets: Option<Vec<AssetWithAltAccessType>>,
    tools: Option<Vec<AgentTool>>,
    omit_output_from_conversation: Option<bool>,
    agent: Option<String>,
    tool_inputs: Option<HashMap<String, HashMap<String, InputTransform>>>,
    pass_flow_input_directly: Option<bool>,
    squash: Option<bool>,
    iteration_label: Option<InputTransform>,
    #[serde(default, deserialize_with = "raw_value_to_input_transform::<_, u32>")]
    failure_threshold: Option<InputTransform>,
    max_iterations: Option<u32>,
    max_duration_secs: Option<u32>,
    #[serde(flatten)]
    concurrency_settings: ConcurrencySettingsWithCustom,
}

impl<'de> Deserialize<'de> for FlowModuleValue {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        let untagged: UntaggedFlowModuleValue = UntaggedFlowModuleValue::deserialize(deserializer)?;

        match untagged.type_.as_str() {
            "script" => Ok(FlowModuleValue::Script {
                input_transforms: untagged.input_transforms.unwrap_or_default(),
                path: untagged
                    .path
                    .ok_or_else(|| serde::de::Error::missing_field("path"))?,
                hash: untagged.hash,
                tag_override: untagged.tag_override,
                is_trigger: untagged.is_trigger,
                pass_flow_input_directly: untagged.pass_flow_input_directly,
            }),
            "flow" => Ok(FlowModuleValue::Flow {
                input_transforms: untagged.input_transforms.unwrap_or_default(),
                path: untagged
                    .path
                    .ok_or_else(|| serde::de::Error::missing_field("path"))?,
                tag_override: untagged.tag_override,
                pass_flow_input_directly: untagged.pass_flow_input_directly,
            }),
            "forloopflow" => Ok(FlowModuleValue::ForloopFlow {
                iterator: untagged
                    .iterator
                    .ok_or_else(|| serde::de::Error::missing_field("iterator"))?,
                modules: untagged
                    .modules
                    .ok_or_else(|| serde::de::Error::missing_field("modules"))?,
                modules_node: untagged.modules_node,
                skip_failures: untagged.skip_failures.unwrap_or(true),
                parallel: untagged.parallel.unwrap_or(false),
                parallelism: untagged.parallelism,
                squash: untagged.squash,
                iteration_label: untagged.iteration_label,
                failure_threshold: untagged.failure_threshold,
            }),
            "whileloopflow" => Ok(FlowModuleValue::WhileloopFlow {
                modules: untagged
                    .modules
                    .ok_or_else(|| serde::de::Error::missing_field("modules"))?,
                modules_node: untagged.modules_node,
                skip_failures: untagged.skip_failures.unwrap_or(false),
                squash: untagged.squash,
                max_iterations: untagged.max_iterations,
                max_duration_secs: untagged.max_duration_secs,
                failure_threshold: untagged.failure_threshold,
            }),
            "branchone" => Ok(FlowModuleValue::BranchOne {
                branches: untagged
                    .branches
                    .ok_or_else(|| serde::de::Error::missing_field("branches"))?,
                default: untagged
                    .default
                    .ok_or_else(|| serde::de::Error::missing_field("default"))?,
                default_node: untagged.default_node,
            }),
            "branchall" => Ok(FlowModuleValue::BranchAll {
                branches: untagged
                    .branches
                    .ok_or_else(|| serde::de::Error::missing_field("branches"))?,
                parallel: untagged.parallel.unwrap_or(true),
                parallelism: untagged.parallelism,
            }),
            "trycatch" => Ok(FlowModuleValue::TryCatch {
                try_modules: untagged
                    .try_modules
                    .ok_or_else(|| serde::de::Error::missing_field("try"))?,
                try_node: untagged.try_node,
                catch: untagged
                    .catch
                    .ok_or_else(|| serde::de::Error::missing_field("catch"))?,
                catch_node: untagged.catch_node,
                catch_if: untagged.catch_if.filter(|e| !e.trim().is_empty()),
            }),
            "rawscript" => Ok(FlowModuleValue::RawScript {
                input_transforms: untagged.input_transforms.unwrap_or_default(),
                content: untagged
                    .content
                    .ok_or_else(|| serde::de::Error::missing_field("content"))?,
                lock: untagged.lock,
                path: untagged.path,
                tag: untagged.tag,
                language: untagged
                    .language
                    .ok_or_else(|| serde::de::Error::missing_field("language"))?,
                concurrency_settings: untagged.concurrency_settings,
                is_trigger: untagged.is_trigger,
                assets: untagged.assets,
            }),
            "flowscript" => Ok(FlowModuleValue::FlowScript {
                input_transforms: untagged.input_transforms.unwrap_or_default(),
                id: untagged
                    .id
                    .ok_or_else(|| serde::de::Error::missing_field("id"))?,
                tag: untagged.tag,
                language: untagged
                    .language
                    .ok_or_else(|| serde::de::Error::missing_field("language"))?,
                concurrency_settings: untagged.concurrency_settings,
                is_trigger: untagged.is_trigger,
                assets: untagged.assets,
            }),
            "identity" => Ok(FlowModuleValue::Identity),
            "aiagent" => Ok(FlowModuleValue::AIAgent {
                input_transforms: untagged.input_transforms.unwrap_or_default(),
                // Tools default to empty: a linked agent (see `agent`) resolves its tools from
                // the referenced resource, so the module itself may carry none.
                tools: untagged.tools.unwrap_or_default(),
                tag: untagged.tag,
                omit_output_from_conversation: untagged
                    .omit_output_from_conversation
                    .unwrap_or(false),
                agent: untagged.agent,
                tool_inputs: untagged.tool_inputs.unwrap_or_default(),
            }),
            "aidecision" => Ok(FlowModuleValue::AIDecision {
                input_transforms: untagged.input_transforms.unwrap_or_default(),
                tag: untagged.tag,
            }),
            other => Err(serde::de::Error::unknown_variant(
                other,
                &[
                    "script",
                    "flow",
                    "forloopflow",
                    "whileloopflow",
                    "branchone",
                    "branchall",
                    "trycatch",
                    "rawscript",
                    "identity",
                    "aiagent",
                    "aidecision",
                ],
            )),
        }
    }
}

impl Into<Box<RawValue>> for FlowModuleValue {
    fn into(self) -> Box<RawValue> {
        to_raw_value(&self)
    }
}

pub fn ordered_map<S>(
    value: &HashMap<String, InputTransform>,
    serializer: S,
) -> Result<S::Ok, S::Error>
where
    S: Serializer,
{
    let ordered: BTreeMap<_, _> = value.iter().collect();
    ordered.serialize(serializer)
}

#[derive(Deserialize)]
pub struct ListFlowQuery {
    pub without_description: Option<bool>,
    pub path_start: Option<String>,
    pub path_exact: Option<String>,
    pub edited_by: Option<String>,
    pub show_archived: Option<bool>,
    pub order_by: Option<String>,
    pub order_desc: Option<bool>,
    pub starred_only: Option<bool>,
    pub include_draft_only: Option<bool>,
    pub with_deployment_msg: Option<bool>,
    pub dedicated_worker: Option<bool>,
    pub label: Option<String>,
}

pub fn add_virtual_items_if_necessary(modules: &mut Vec<FlowModule>) {
    if modules.len() > 0
        && (modules[modules.len() - 1].sleep.is_some()
            || modules[modules.len() - 1].suspend.is_some())
    {
        modules.push(FlowModule {
            id: format!("{}-v", modules[modules.len() - 1].id),
            value: to_raw_value(&FlowModuleValue::Identity),
            stop_after_if: None,
            stop_after_all_iters_if: None,
            summary: Some("Virtual module needed for suspend/sleep when last module".to_string()),
            mock: None,
            retry: None,
            sleep: None,
            suspend: None,
            cache_ttl: None,
            cache_ignore_s3_path: None,
            timeout: None,
            priority: None,
            delete_after_use: None,
            delete_after_secs: None,
            continue_on_error: None,
            skip_if: None,
            apply_preprocessor: None,
            pass_flow_input_directly: None,
            debouncing: None,
            job_token_scopes: None,
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn loops_in_branches(levels: usize) -> String {
        let mut module =
            r#"{"id":"leaf","summary":"[[{{","value":{"type":"identity"}}"#.to_string();
        for i in 0..levels {
            module = if i % 2 == 0 {
                format!(
                    r#"{{"id":"l{i}","value":{{"type":"forloopflow","iterator":{{"type":"javascript","expr":"[1]"}},"skip_failures":false,"modules":[{module}]}}}}"#
                )
            } else {
                format!(
                    r#"{{"id":"b{i}","value":{{"type":"branchone","branches":[{{"expr":"true","modules":[{module}]}}],"default":[]}}}}"#
                )
            };
        }
        format!(r#"{{"modules":[{module}]}}"#)
    }

    #[test]
    fn flow_value_nesting_is_bounded() {
        let nested: FlowValue = serde_json::from_str(&loops_in_branches(24)).unwrap();
        let mut steps = 0;
        FlowModule::traverse_modules(&nested.modules, &mut |_| {
            steps += 1;
            Ok(())
        })
        .unwrap();
        assert_eq!(steps, 25);
        assert_eq!(
            serde_json::to_value(&nested).unwrap(),
            serde_json::from_str::<serde_json::Value>(&loops_in_branches(24)).unwrap()
        );

        let err = serde_json::from_str::<FlowValue>(&loops_in_branches(4000)).unwrap_err();
        assert!(err.to_string().contains("over the limit of 128"), "{err}");
        assert_eq!(json_nesting(r#"{"a":[1,"]"],"b":2}"#), (2, 24));
        let body = json!({ "path": "f/a/b", "summary": "", "value": { "modules": [] } })
            .to_string()
            .replace(r#"{"modules":[]}"#, &loops_in_branches(4000));
        assert!(serde_json::from_str::<NewFlow>(&body).is_err());
    }

    #[test]
    fn edit_flow_defaults_path_from_url_and_renames_when_given() {
        // An omitted body path resolves to the URL path; an explicit body path renames.
        let ef: EditFlow =
            serde_json::from_value(json!({ "summary": "s", "value": { "modules": [] } })).unwrap();
        assert_eq!(ef.into_new_flow("f/team/my_flow").path, "f/team/my_flow");

        let ef: EditFlow = serde_json::from_value(
            json!({ "path": "f/team/renamed", "summary": "s", "value": { "modules": [] } }),
        )
        .unwrap();
        assert_eq!(ef.into_new_flow("f/team/my_flow").path, "f/team/renamed");
    }

    #[test]
    fn flow_value_ignores_notes_and_groups() {
        // FlowValue should parse successfully even when notes/groups are present —
        // it just ignores them (they're not its fields).
        let input = json!({
            "modules": [],
            "notes": [{"id": "n1", "text": "hello", "color": "yellow", "type": "free"}],
            "groups": [{"start_id": "a", "end_id": "b", "summary": "grp"}]
        });
        let val: FlowValue = serde_json::from_value(input).unwrap();
        assert_eq!(val.modules.len(), 0);

        // Round-trip through FlowValue drops notes/groups (by design)
        let output = serde_json::to_string(&val).unwrap();
        assert!(!output.contains("notes"));
        assert!(!output.contains("groups"));
    }

    #[test]
    fn flow_value_parses_modules() {
        let input = json!({
            "modules": [{
                "id": "a",
                "value": {"type": "identity"}
            }],
            "notes": [{"id": "n1", "text": "t", "color": "blue", "type": "free"}]
        });
        let val: FlowValue = serde_json::from_value(input).unwrap();
        assert_eq!(val.modules.len(), 1);
    }

    #[test]
    fn suspend_skin_unknown_value_falls_back_to_detailed() {
        let skin_of = |skin: &str| {
            let val: FlowValue = serde_json::from_value(json!({
                "modules": [{
                    "id": "a",
                    "value": {"type": "identity"},
                    "suspend": {"required_events": 1, "skin": skin}
                }]
            }))
            .unwrap();
            val.modules[0].suspend.as_ref().unwrap().skin
        };
        assert_eq!(skin_of("minimal"), Some(ApprovalSkin::Minimal));
        assert_eq!(skin_of("not_a_skin_yet"), Some(ApprovalSkin::Detailed));
    }

    #[test]
    fn agent_tool_keeps_description_through_locking() {
        // #10244: the dependency job rebuilds each tool from its locked FlowModule; the
        // tool description lives only on AgentTool and must survive that round-trip.
        let mut tool: AgentTool = serde_json::from_value(json!({
            "id": "b",
            "summary": "my_tool",
            "description": "when to call me",
            "value": {
                "tool_type": "flowmodule",
                "type": "rawscript",
                "content": "def main(): return 1",
                "language": "python3",
                "input_transforms": {}
            }
        }))
        .unwrap();

        let mut locked: FlowModule = Option::<FlowModule>::from(&tool).unwrap();
        locked.value = to_raw_value(&json!({
            "type": "rawscript",
            "content": "def main(): return 1",
            "language": "python3",
            "lock": "# py: 3.11",
            "input_transforms": {}
        }));
        tool.update_from_module(locked);

        assert_eq!(tool.description.as_deref(), Some("when to call me"));
        assert_eq!(tool.summary.as_deref(), Some("my_tool"));
        assert!(serde_json::to_string(&tool.value)
            .unwrap()
            .contains("# py: 3.11"));
    }

    #[test]
    fn flow_rejects_absolute_step_path() {
        // #9751: an absolute local path baked into a step must be rejected on deploy.
        let bad = json!({
            "path": "f/test/flow",
            "summary": "",
            "value": { "modules": [{
                "id": "validate_onboard_target",
                "value": {
                    "type": "script",
                    "path": "/tmp/tmp.X/f/ops/scripts/clean_device/pre_clean",
                    "input_transforms": {}
                }
            }]}
        });
        let err = serde_json::from_value::<NewFlow>(bad)
            .unwrap_err()
            .to_string();
        assert!(
            err.contains("not a workspace path"),
            "unexpected error: {err}"
        );
        assert!(
            err.contains("validate_onboard_target"),
            "error should name the step: {err}"
        );
    }

    #[test]
    fn flow_rejects_absolute_step_path_in_nested_module() {
        let bad = json!({
            "path": "f/test/flow",
            "summary": "",
            "value": { "modules": [{
                "id": "loop",
                "value": {
                    "type": "forloopflow",
                    "iterator": {"type": "javascript", "expr": "[1]"},
                    "modules": [{
                        "id": "inner",
                        "value": {"type": "script", "path": "/abs/path", "input_transforms": {}}
                    }]
                }
            }]}
        });
        let err = serde_json::from_value::<NewFlow>(bad)
            .unwrap_err()
            .to_string();
        assert!(
            err.contains("not a workspace path"),
            "unexpected error: {err}"
        );
    }

    #[test]
    fn flow_rejects_absolute_path_in_failure_and_preprocessor_modules() {
        for slot in ["failure_module", "preprocessor_module"] {
            // Build the value with the slot as an explicit (interpolated) key.
            let mut value = serde_json::Map::new();
            value.insert("modules".to_string(), json!([]));
            value.insert(
                slot.to_string(),
                json!({
                    "id": slot,
                    "value": {"type": "script", "path": "/abs/path", "input_transforms": {}}
                }),
            );
            let bad = json!({ "path": "f/test/flow", "summary": "", "value": value });
            let err = serde_json::from_value::<NewFlow>(bad)
                .unwrap_err()
                .to_string();
            assert!(
                err.contains("not a workspace path"),
                "{slot} should be validated, got: {err}"
            );
        }
    }

    #[test]
    fn flow_accepts_workspace_step_paths() {
        for p in [
            "f/ops/scripts/x",
            "u/me/y",
            "g/grp/z",
            "hub/123/foo",
            "", // tolerated for incomplete steps
        ] {
            let ok = json!({
                "path": "f/test/flow",
                "summary": "",
                "value": { "modules": [{
                    "id": "a",
                    "value": {"type": "script", "path": p, "input_transforms": {}}
                }]}
            });
            assert!(
                serde_json::from_value::<NewFlow>(ok).is_ok(),
                "path {p:?} should be accepted"
            );
        }
    }

    #[test]
    fn ai_agent_omit_output_from_conversation_defaults_to_false() {
        let input = json!({
            "type": "aiagent",
            "tools": [],
            "input_transforms": {}
        });

        let val: FlowModuleValue = serde_json::from_value(input).unwrap();
        let FlowModuleValue::AIAgent { omit_output_from_conversation, .. } = val else {
            panic!("expected aiagent module");
        };

        assert!(!omit_output_from_conversation);
    }

    #[test]
    fn ai_agent_omit_output_from_conversation_preserves_true() {
        let input = json!({
            "type": "aiagent",
            "tools": [],
            "input_transforms": {},
            "omit_output_from_conversation": true
        });

        let val: FlowModuleValue = serde_json::from_value(input).unwrap();
        let FlowModuleValue::AIAgent { omit_output_from_conversation, .. } = val else {
            panic!("expected aiagent module");
        };

        assert!(omit_output_from_conversation);
    }

    #[test]
    fn ai_agent_tag_round_trips() {
        let input = json!({
            "type": "aiagent",
            "tools": [],
            "input_transforms": {},
            "tag": "bedrock"
        });

        let val: FlowModuleValue = serde_json::from_value(input).unwrap();
        let FlowModuleValue::AIAgent { ref tag, .. } = val else {
            panic!("expected aiagent module");
        };
        assert_eq!(tag.as_deref(), Some("bedrock"));

        let output = serde_json::to_string(&val).unwrap();
        assert!(output.contains("\"tag\":\"bedrock\""));
    }

    #[test]
    fn ai_agent_tag_defaults_to_none_and_is_omitted_when_serializing() {
        let input = json!({
            "type": "aiagent",
            "tools": [],
            "input_transforms": {}
        });

        let val: FlowModuleValue = serde_json::from_value(input).unwrap();
        let FlowModuleValue::AIAgent { ref tag, .. } = val else {
            panic!("expected aiagent module");
        };
        assert!(tag.is_none());

        let output = serde_json::to_string(&val).unwrap();
        assert!(!output.contains("tag"));
    }

    #[test]
    fn retry_omits_default_constant_and_exponential() {
        // A constant-only retry must not materialize a default exponential block
        // on serialization (and vice-versa). Round-trips through Retry used to
        // emit seconds:0 / random_factor:null, which the CLI linter rejected.
        let input = json!({ "constant": { "attempts": 1, "seconds": 60 } });
        let retry: Retry = serde_json::from_value(input).unwrap();

        // Deserialization still fills in defaults in memory.
        assert_eq!(retry.exponential, ExponentialDelay::default());

        let output = serde_json::to_value(&retry).unwrap();
        assert!(output.get("constant").is_some());
        assert!(output.get("exponential").is_none());

        // A fully-default retry serializes to an empty object.
        let empty = serde_json::to_value(&Retry::default()).unwrap();
        assert_eq!(empty, json!({}));
    }

    #[test]
    fn exponential_retry_without_random_factor_omits_it() {
        // A non-default exponential retry with no random_factor must not gain
        // random_factor:null on a round-trip (the flow-dependencies job writes
        // that value back to flow.yaml, and the CLI linter rejects null).
        let input = json!({ "exponential": { "attempts": 3, "multiplier": 1, "seconds": 2 } });
        let retry: Retry = serde_json::from_value(input.clone()).unwrap();
        assert_eq!(serde_json::to_value(&retry).unwrap(), input);

        // A set random_factor still round-trips.
        let input = json!({
            "exponential": { "attempts": 3, "multiplier": 1, "seconds": 2, "random_factor": 10 }
        });
        let retry: Retry = serde_json::from_value(input.clone()).unwrap();
        assert_eq!(serde_json::to_value(&retry).unwrap(), input);
    }

    #[test]
    fn exponential_retry_multiplier_error_is_clear() {
        for multiplier in [json!(0.4), json!(1.0), json!(70000), json!(-1)] {
            let input =
                json!({ "exponential": { "attempts": 3, "multiplier": multiplier, "seconds": 2 } });
            let err = serde_json::from_value::<Retry>(input)
                .unwrap_err()
                .to_string();
            assert!(
                err.contains("retry multiplier must be a whole number"),
                "{err}"
            );
        }
        let input = json!({ "exponential": { "attempts": 3, "multiplier": 65535, "seconds": 2 } });
        assert_eq!(
            serde_json::from_value::<Retry>(input)
                .unwrap()
                .exponential
                .multiplier,
            65535
        );
    }

    #[test]
    fn branch_without_skip_failure_keeps_failing_the_flow() {
        // An absent skip_failure means "a failing branch fails the flow" to the
        // worker and the flow editor; a round-trip must preserve that.
        let input = json!({
            "type": "branchall",
            "branches": [{ "modules": [] }, { "modules": [], "skip_failure": true }]
        });
        let val: FlowModuleValue = serde_json::from_value(input).unwrap();
        let output = serde_json::to_value(&val).unwrap();
        let reparsed: FlowModuleWithBranches = serde_json::from_value(output).unwrap();
        let skips: Vec<bool> = reparsed
            .branches
            .iter()
            .map(|b| b.skip_failure.unwrap_or(false))
            .collect();
        assert_eq!(skips, vec![false, true]);
    }

    #[test]
    fn branchall_parallelism_round_trips() {
        // Deploying a flow re-serializes every module value; a dropped cap would start
        // every branch at once.
        let input = json!({ "type": "branchall", "branches": [], "parallelism": 2 });
        let val: FlowModuleValue = serde_json::from_value(input).unwrap();
        let output = serde_json::to_value(&val).unwrap();
        assert_eq!(
            output["parallelism"],
            json!({ "type": "static", "value": 2 })
        );
    }

    #[test]
    fn stop_after_if_omits_null_error_message() {
        let input = json!({ "expr": "result == 404", "skip_if_stopped": true });
        let stop: StopAfterIf = serde_json::from_value(input).unwrap();
        assert!(stop.error_message.is_none());

        let output = serde_json::to_value(&stop).unwrap();
        assert!(output.get("error_message").is_none());

        // A set error message still round-trips.
        let with_msg = StopAfterIf {
            expr: "true".to_string(),
            skip_if_stopped: false,
            error_message: Some("boom".to_string()),
            error_include_result: false,
        };
        let output = serde_json::to_value(&with_msg).unwrap();
        assert_eq!(
            output.get("error_message").and_then(|v| v.as_str()),
            Some("boom")
        );
    }
}
