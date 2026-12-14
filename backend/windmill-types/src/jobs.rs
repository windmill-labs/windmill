use std::collections::HashMap;

use serde::{Deserialize, Serialize};
use serde_json::value::RawValue;
use sqlx::types::Json;
use uuid::Uuid;

use crate::{
    apps::AppScriptId,
    flow_status::{FlowStatus, RestartedFrom},
    flows::{FlowNodeId, FlowValue, Retry},
    runnable_settings::{ConcurrencySettings, ConcurrencySettingsWithCustom, DebouncingSettings},
    scripts::{ScriptHash, ScriptLang, ScriptModule},
};

#[derive(Debug, Deserialize, Clone)]
pub struct DynamicInput {
    #[serde(rename = "x-windmill-dyn-select-code")]
    pub x_windmill_dyn_select_code: String,
    #[serde(rename = "x-windmill-dyn-select-lang")]
    pub x_windmill_dyn_select_lang: ScriptLang,
}

#[derive(sqlx::Type, Serialize, Deserialize, Debug, Clone)]
#[sqlx(type_name = "JOB_TRIGGER_KIND", rename_all = "lowercase")]
#[serde(rename_all = "lowercase")]
pub enum JobTriggerKind {
    Webhook,
    Http,
    Websocket,
    Kafka,
    Email,
    Nats,
    Mqtt,
    Amqp,
    Sqs,
    Postgres,
    Schedule,
    Gcp,
    Azure,
    Nextcloud,
    Google,
    Github,
    #[serde(rename = "ci_test")]
    #[sqlx(rename = "ci_test")]
    CiTest,
    // A run dispatched because an upstream pipeline script wrote an asset
    // this runnable subscribes to via `// on s3://...` annotations.
    Asset,
    // A run pushed by the pipeline freshness watchdog (EE) because the
    // script's `// freshness` window elapsed without a successful run.
    Freshness,
    // A run launched by a deployed app's runtime (`execute_component`). `trigger`
    // carries the app path. This is the authoritative app-origination marker: a
    // direct `/jobs/run` cannot set it, so it distinguishes files an app actually
    // produced from files a viewer forged by running a declared runnable directly.
    App,
    // A run started from the browser (the `/jobs/run*` request carried the session token
    // minted at login), stamped only once every worker decodes it (`trigger_or_fallback`).
    // Attribution, not authority, unlike `App` — a member can have a session token minted for
    // a script (`/users/refresh_token`), so no access decision may gate on it.
    Ui,
}

impl JobTriggerKind {
    pub const fn as_str(&self) -> &'static str {
        match self {
            JobTriggerKind::Webhook => "webhook",
            JobTriggerKind::Http => "http",
            JobTriggerKind::Websocket => "websocket",
            JobTriggerKind::Kafka => "kafka",
            JobTriggerKind::Email => "email",
            JobTriggerKind::Nats => "nats",
            JobTriggerKind::Mqtt => "mqtt",
            JobTriggerKind::Amqp => "amqp",
            JobTriggerKind::Sqs => "sqs",
            JobTriggerKind::Postgres => "postgres",
            JobTriggerKind::Schedule => "schedule",
            JobTriggerKind::Gcp => "gcp",
            JobTriggerKind::Azure => "azure",
            JobTriggerKind::Nextcloud => "nextcloud",
            JobTriggerKind::Google => "google",
            JobTriggerKind::Github => "github",
            JobTriggerKind::CiTest => "ci_test",
            JobTriggerKind::Asset => "asset",
            JobTriggerKind::Freshness => "freshness",
            JobTriggerKind::App => "app",
            JobTriggerKind::Ui => "ui",
        }
    }
}

impl std::fmt::Display for JobTriggerKind {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.as_str())
    }
}

/// `v2_job.trigger_kind` as a worker reads it back, kept as the raw label rather than as
/// [`JobTriggerKind`]. A worker has to keep running jobs stamped with a kind added after it was
/// built, and decoding into the enum turns an unfamiliar label into a hard error — sqlx on the
/// pull query, serde on the agent-worker payload — which strands the job instead of running it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct TriggerKindLabel(pub String);

impl TriggerKindLabel {
    pub fn is(&self, kind: JobTriggerKind) -> bool {
        self.0 == kind.as_str()
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl From<JobTriggerKind> for TriggerKindLabel {
    fn from(kind: JobTriggerKind) -> Self {
        Self(kind.as_str().to_string())
    }
}

impl sqlx::Type<sqlx::Postgres> for TriggerKindLabel {
    fn type_info() -> sqlx::postgres::PgTypeInfo {
        sqlx::postgres::PgTypeInfo::with_name("JOB_TRIGGER_KIND")
    }
}

impl<'r> sqlx::Decode<'r, sqlx::Postgres> for TriggerKindLabel {
    fn decode(value: sqlx::postgres::PgValueRef<'r>) -> Result<Self, sqlx::error::BoxDynError> {
        Ok(Self(
            <&str as sqlx::Decode<sqlx::Postgres>>::decode(value)?.to_owned(),
        ))
    }
}

#[derive(sqlx::Type, Serialize, Deserialize, Debug, PartialEq, Copy, Clone, Default)]
#[sqlx(type_name = "JOB_KIND", rename_all = "lowercase")]
#[serde(rename_all(serialize = "lowercase", deserialize = "lowercase"))]
pub enum JobKind {
    Script,
    #[allow(non_camel_case_types)]
    Script_Hub,
    Preview,
    Dependencies,
    Flow,
    FlowPreview,
    SingleStepFlow,
    Identity,
    FlowDependencies,
    AppDependencies,
    #[default]
    Noop,
    DeploymentCallback,
    FlowScript,
    FlowNode,
    AppScript,
    AIAgent,
    #[serde(rename = "unassigned_script")]
    #[sqlx(rename = "unassigned_script")]
    UnassignedScript,
    #[serde(rename = "unassigned_flow")]
    #[sqlx(rename = "unassigned_flow")]
    UnassignedFlow,
    #[serde(rename = "unassigned_singlestepflow")]
    #[sqlx(rename = "unassigned_singlestepflow")]
    UnassignedSinglestepFlow,
}

#[derive(sqlx::Type, Serialize, Deserialize, Debug, PartialEq, Copy, Clone)]
#[sqlx(type_name = "JOB_STATUS", rename_all = "lowercase")]
#[serde(rename_all(serialize = "lowercase", deserialize = "lowercase"))]
pub enum JobStatus {
    Success,
    Failure,
    Canceled,
    Skipped,
}

impl JobKind {
    pub fn as_str(&self) -> &'static str {
        match self {
            JobKind::Script => "script",
            JobKind::Script_Hub => "script_hub",
            JobKind::Preview => "preview",
            JobKind::Dependencies => "dependencies",
            JobKind::Flow => "flow",
            JobKind::FlowPreview => "flowpreview",
            JobKind::SingleStepFlow => "singlestepflow",
            JobKind::Identity => "identity",
            JobKind::FlowDependencies => "flowdependencies",
            JobKind::AppDependencies => "appdependencies",
            JobKind::Noop => "noop",
            JobKind::DeploymentCallback => "deploymentcallback",
            JobKind::FlowScript => "flowscript",
            JobKind::FlowNode => "flownode",
            JobKind::AppScript => "appscript",
            JobKind::AIAgent => "aiagent",
            JobKind::UnassignedScript => "unassigned_script",
            JobKind::UnassignedFlow => "unassigned_flow",
            JobKind::UnassignedSinglestepFlow => "unassigned_singlestepflow",
        }
    }

    pub fn is_flow(&self) -> bool {
        matches!(
            self,
            JobKind::Flow | JobKind::FlowPreview | JobKind::SingleStepFlow | JobKind::FlowNode
        )
    }

    pub fn is_dependency(&self) -> bool {
        matches!(
            self,
            JobKind::FlowDependencies | JobKind::AppDependencies | JobKind::Dependencies
        )
    }

    pub fn is_preview(&self) -> bool {
        matches!(self, JobKind::Preview | JobKind::FlowPreview)
    }
}

#[derive(sqlx::FromRow, Debug, Serialize, Clone)]
pub struct QueuedJob {
    pub workspace_id: String,
    pub id: Uuid,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub parent_job: Option<Uuid>,
    pub created_by: String,
    pub created_at: chrono::DateTime<chrono::Utc>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub started_at: Option<chrono::DateTime<chrono::Utc>>,
    pub scheduled_for: chrono::DateTime<chrono::Utc>,
    pub running: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub script_hash: Option<ScriptHash>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub script_path: Option<String>,
    pub script_entrypoint_override: Option<String>,
    pub args: Option<Json<HashMap<String, Box<RawValue>>>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub logs: Option<String>,
    pub canceled: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub canceled_by: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub canceled_reason: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_ping: Option<chrono::DateTime<chrono::Utc>>,
    pub job_kind: JobKind,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub schedule_path: Option<String>,
    pub permissioned_as: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub flow_status: Option<Json<Box<RawValue>>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub workflow_as_code_status: Option<Json<Box<RawValue>>>,
    pub is_flow_step: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub language: Option<ScriptLang>,
    pub same_worker: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pre_run_error: Option<String>,
    pub email: String,
    pub visible_to_owner: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub suspend: Option<i32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mem_peak: Option<i32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub root_job: Option<Uuid>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub leaf_jobs: Option<serde_json::Value>,
    pub tag: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub concurrent_limit: Option<i32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub concurrency_time_window_s: Option<i32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub timeout: Option<i32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub flow_step_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cache_ttl: Option<i32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cache_ignore_s3_path: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub priority: Option<i16>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub preprocessed: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub runnable_settings_handle: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub labels: Option<Vec<String>>,
    // True when this job is a native retry attempt (has a native_retry_attempt
    // marker). Lets the run-page chain distinguish real retries from other
    // same-script children (e.g. WAC inline children). The list and single-job
    // GET endpoints select it; `#[sqlx(default)]` lets any other query omit the
    // column and default to None.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[sqlx(default)]
    pub is_retry: Option<bool>,
    // How the run was started. NULL on every job pushed before the API began stamping it, and
    // on the paths that still don't, so the run page treats it as "unknown" rather than
    // "manual". `#[sqlx(default)]` lets the queries that don't select it omit the column, and
    // the label type keeps a kind added after this binary was built readable instead of fatal.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[sqlx(default)]
    pub trigger_kind: Option<TriggerKindLabel>,
    // `v2_job.trigger`: the path of the trigger, schedule or app that started the run.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[sqlx(default)]
    pub trigger_path: Option<String>,
}

impl QueuedJob {
    pub fn script_path(&self) -> &str {
        self.script_path
            .as_ref()
            .map(String::as_str)
            .unwrap_or("tmp/main")
    }
    pub fn is_flow(&self) -> bool {
        self.job_kind.is_flow()
    }

    pub fn full_path_with_workspace(&self) -> String {
        format!(
            "{}/{}/{}",
            self.workspace_id,
            if self.is_flow() { "flow" } else { "script" },
            self.script_path()
        )
    }

    pub fn parse_flow_status(&self) -> Option<FlowStatus> {
        self.flow_status
            .as_ref()
            .and_then(|v| serde_json::from_str::<FlowStatus>((**v).get()).ok())
    }
}

impl Default for QueuedJob {
    fn default() -> Self {
        Self {
            workspace_id: "".to_string(),
            id: Uuid::default(),
            parent_job: None,
            created_by: "".to_string(),
            created_at: chrono::Utc::now(),
            started_at: None,
            scheduled_for: chrono::Utc::now(),
            running: false,
            script_hash: None,
            script_path: None,
            args: None,
            logs: None,
            canceled: false,
            canceled_by: None,
            canceled_reason: None,
            last_ping: None,
            job_kind: JobKind::Identity,
            schedule_path: None,
            permissioned_as: "".to_string(),
            workflow_as_code_status: None,
            flow_status: None,
            is_flow_step: false,
            language: None,
            script_entrypoint_override: None,
            same_worker: false,
            pre_run_error: None,
            email: "".to_string(),
            visible_to_owner: false,
            suspend: None,
            mem_peak: None,
            root_job: None,
            leaf_jobs: None,
            tag: "deno".to_string(),
            concurrent_limit: None,
            concurrency_time_window_s: None,
            timeout: None,
            flow_step_id: None,
            cache_ttl: None,
            cache_ignore_s3_path: None,
            priority: None,
            preprocessed: None,
            runnable_settings_handle: None,
            labels: None,
            is_retry: None,
            trigger_kind: None,
            trigger_path: None,
        }
    }
}

#[derive(Debug, sqlx::FromRow, Serialize, Clone)]
pub struct CompletedJob {
    pub workspace_id: String,
    pub id: Uuid,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub parent_job: Option<Uuid>,
    pub created_by: String,
    pub created_at: chrono::DateTime<chrono::Utc>,
    pub started_at: Option<chrono::DateTime<chrono::Utc>>,
    pub completed_at: Option<chrono::DateTime<chrono::Utc>>,
    pub duration_ms: i64,
    pub success: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub script_hash: Option<ScriptHash>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub script_path: Option<String>,
    pub args: Option<sqlx::types::Json<HashMap<String, Box<RawValue>>>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub result: Option<sqlx::types::Json<Box<RawValue>>>,
    pub result_columns: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub logs: Option<String>,
    pub deleted: bool,
    pub canceled: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub canceled_by: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub canceled_reason: Option<String>,
    pub job_kind: JobKind,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub schedule_path: Option<String>,
    pub permissioned_as: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub flow_status: Option<sqlx::types::Json<Box<RawValue>>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub workflow_as_code_status: Option<sqlx::types::Json<Box<RawValue>>>,
    pub is_flow_step: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub language: Option<ScriptLang>,
    pub is_skipped: bool,
    pub email: String,
    pub visible_to_owner: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mem_peak: Option<i32>,
    pub tag: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub priority: Option<i16>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub labels: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub preprocessed: Option<bool>,
    // True when this job is a native retry attempt (has a native_retry_attempt
    // marker). Lets the run-page chain distinguish real retries from other
    // same-script children (e.g. WAC inline children). The list and single-job
    // GET endpoints select it; `#[sqlx(default)]` lets any other query omit the
    // column and default to None.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[sqlx(default)]
    pub is_retry: Option<bool>,
    // True when this failure has been marked handled (has a job_resolution row), so
    // triage surfaces stop rendering it red. `status` stays 'failure' either way.
    // The details are only selected by the single-job GET; the runs list carries
    // `resolved` alone to keep its payload small.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[sqlx(default)]
    pub resolved: Option<bool>,
    // None does NOT imply automatic: attribution is enterprise-only, so a manual resolution in
    // CE is also None, and list responses omit it deliberately. Use `resolved_automatically`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[sqlx(default)]
    pub resolved_by: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[sqlx(default)]
    pub resolved_at: Option<chrono::DateTime<chrono::Utc>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[sqlx(default)]
    pub resolution_note: Option<String>,
    // True when a succeeding retry resolved this, rather than a person. Explicit rather than
    // inferred from a NULL `resolved_by`, which is also NULL for a manual resolution outside
    // enterprise (attribution is an EE feature).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[sqlx(default)]
    pub resolved_automatically: Option<bool>,
    // How the run was started. NULL on every job pushed before the API began stamping it, and
    // on the paths that still don't, so the run page treats it as "unknown" rather than
    // "manual". `#[sqlx(default)]` lets the queries that don't select it omit the column, and
    // the label type keeps a kind added after this binary was built readable instead of fatal.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[sqlx(default)]
    pub trigger_kind: Option<TriggerKindLabel>,
    // `v2_job.trigger`: the path of the trigger, schedule or app that started the run.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[sqlx(default)]
    pub trigger_path: Option<String>,
}

impl CompletedJob {
    pub fn json_result(&self) -> Option<serde_json::Value> {
        self.result
            .as_ref()
            .map(|r| serde_json::from_str(r.get()).ok())
            .flatten()
    }

    pub fn parse_flow_status(&self) -> Option<FlowStatus> {
        self.flow_status
            .as_ref()
            .and_then(|v| serde_json::from_str::<FlowStatus>((**v).get()).ok())
    }
}

#[derive(Debug, Clone)]
pub enum JobPayload {
    ScriptHub {
        path: String,
        apply_preprocessor: bool,
    },
    ScriptHash {
        hash: ScriptHash,
        path: String,
        cache_ttl: Option<i32>,
        cache_ignore_s3_path: Option<bool>,
        dedicated_worker: Option<bool>,
        language: ScriptLang,
        priority: Option<i16>,
        apply_preprocessor: bool,
        concurrency_settings: ConcurrencySettings,
        debouncing_settings: DebouncingSettings,
        labels: Option<Vec<String>>,
        /// The script's `job_token_scopes` setting, read with the rest of the payload.
        job_token_scopes: Option<Vec<String>>,
    },
    FlowNode {
        id: FlowNodeId,
        path: String,
        /// See [`crate::flow_status::FlowStatus::no_inherited_flow_env`].
        no_inherited_flow_env: bool,
    },
    FlowScript {
        id: FlowNodeId,
        path: String,
        language: ScriptLang,
        cache_ttl: Option<i32>,
        cache_ignore_s3_path: Option<bool>,
        dedicated_worker: Option<bool>,
        concurrency_settings: ConcurrencySettings,
    },
    AppScript {
        id: AppScriptId,
        path: Option<String>,
        language: ScriptLang,
        cache_ttl: Option<i32>,
    },
    Code(RawCode),
    Dependencies {
        path: String,
        hash: ScriptHash,
        language: ScriptLang,
        dedicated_worker: Option<bool>,
        debouncing_settings: DebouncingSettings,
    },
    /// Compile a deployed script's binary and push it to the instance object store, so its
    /// first run does not pay the compile. Runs as a `dependencies` job — it needs the same
    /// worker-side toolchain and job dir — but generates no lock and touches no script row.
    BuildBinary {
        path: String,
        hash: ScriptHash,
        language: ScriptLang,
    },
    FlowDependencies {
        path: String,
        dedicated_worker: Option<bool>,
        version: i64,
        debouncing_settings: DebouncingSettings,
    },
    AppDependencies {
        path: String,
        version: i64,
        debouncing_settings: DebouncingSettings,
    },
    RawFlowDependencies {
        path: String,
        flow_value: FlowValue,
    },
    RawScriptDependencies {
        script_path: String,
        content: String,
        language: ScriptLang,
    },
    Flow {
        path: String,
        dedicated_worker: Option<bool>,
        apply_preprocessor: bool,
        version: i64,
        labels: Option<Vec<String>>,
        /// The flow's `job_token_scopes` setting, read with the rest of the payload.
        job_token_scopes: Option<Vec<String>>,
    },
    RestartedFlow {
        completed_job_id: Uuid,
        step_id: String,
        branch_or_iteration_n: Option<usize>,
        flow_version: Option<i64>,
        /// Optional locked branch for BranchOne nested restart at the top level of this run.
        branch_chosen: Option<crate::flow_status::BranchChosen>,
        /// Optional nested restart chain. When Some, the worker for the spawned flow,
        /// upon reaching `step_id`, should spawn the inner child as a `RestartedFlow`
        /// using this chain rather than fresh-launching it.
        nested: Option<Box<crate::flow_status::RestartedFrom>>,
        /// See `RestartedFrom::failed_only`.
        failed_only: bool,
        /// See `RestartedFrom::from_failed_step`.
        from_failed_step: bool,
    },
    RawFlow {
        value: FlowValue,
        path: Option<String>,
        restarted_from: Option<RestartedFrom>,
    },
    SingleStepFlow {
        path: String,
        hash: Option<ScriptHash>,
        flow_version: Option<i64>,
        // Set when wrapping a script (not a flow). Lets `push` materialize a
        // bare-script-with-retry as a native retryable `Script` job instead of
        // spawning a one-step flow.
        language: Option<ScriptLang>,
        args: HashMap<String, Box<serde_json::value::RawValue>>,
        retry: Option<Retry>,
        error_handler_path: Option<String>,
        error_handler_args: Option<HashMap<String, Box<RawValue>>>,
        skip_handler: Option<SkipHandler>,
        cache_ttl: Option<i32>,
        cache_ignore_s3_path: Option<bool>,
        priority: Option<i16>,
        tag_override: Option<String>,
        trigger_path: Option<String>,
        apply_preprocessor: bool,
        concurrency_settings: ConcurrencySettings,
        debouncing_settings: DebouncingSettings,
    },
    DeploymentCallback {
        path: String,
        debouncing_settings: DebouncingSettings,
        // Per-invocation suffix appended to the `{workspace_id}:git_sync` concurrency key.
        // Used in promotion mode so sync jobs targeting different branches run in parallel
        // instead of serializing through a single workspace-wide key.
        concurrency_key_append: Option<String>,
    },
    /// Passes its input through. Also stands in for a step that is mocked or skipped, which
    /// the audit entry records.
    Identity {
        mocked: bool,
        skipped: bool,
    },
    Noop,
    AIAgent {
        path: String,
    },
}

impl JobPayload {
    /// Whether the payload itself declares a dedicated worker, in which case `push` replaces
    /// whatever tag it is handed and the caller's tag never reaches the queue.
    ///
    /// This reads what the payload carries, not what `push` will conclude: a `SingleStepFlow`
    /// loads the flag from the script row at push time and reports `false` here. That only
    /// matters to a caller reasoning about the tag, and for those the answer is the same either
    /// way, since `push` replaces the tag in exactly the case this misses.
    pub fn is_dedicated_worker(&self) -> bool {
        let dedicated_worker = match self {
            JobPayload::ScriptHash { dedicated_worker, .. }
            | JobPayload::FlowScript { dedicated_worker, .. }
            | JobPayload::Dependencies { dedicated_worker, .. }
            | JobPayload::FlowDependencies { dedicated_worker, .. }
            | JobPayload::Flow { dedicated_worker, .. } => dedicated_worker,
            JobPayload::Code(raw) => &raw.dedicated_worker,
            _ => &None,
        };
        dedicated_worker.is_some_and(|x| x)
    }
}

#[derive(Clone, Serialize, Deserialize, Debug)]
pub struct SkipHandler {
    pub path: String,
    pub args: HashMap<String, Box<RawValue>>,
    pub stop_condition: String,
    pub stop_message: String,
}

#[derive(Clone, Deserialize, Debug, Default)]
pub struct RawCode {
    pub content: String,
    pub path: Option<String>,
    pub hash: Option<i64>,
    pub language: ScriptLang,
    pub lock: Option<String>,
    pub cache_ttl: Option<i32>,
    pub cache_ignore_s3_path: Option<bool>,
    pub dedicated_worker: Option<bool>,
    pub tag: Option<String>,
    #[serde(flatten)]
    pub concurrency_settings: ConcurrencySettingsWithCustom,
    #[serde(flatten)]
    pub debouncing_settings: DebouncingSettings,
    pub modules: Option<HashMap<String, ScriptModule>>,
}

impl JobPayload {
    pub fn job_kind(&self) -> JobKind {
        match self {
            JobPayload::Noop => JobKind::Noop,
            JobPayload::Identity { .. } => JobKind::Identity,
            JobPayload::Code { .. } => JobKind::Preview,
            JobPayload::AIAgent { .. } => JobKind::AIAgent,
            JobPayload::FlowNode { .. } => JobKind::FlowNode,
            JobPayload::ScriptHash { .. } => JobKind::Script,
            JobPayload::AppScript { .. } => JobKind::AppScript,
            JobPayload::RawFlow { .. } => JobKind::FlowPreview,
            JobPayload::ScriptHub { .. } => JobKind::Script_Hub,
            JobPayload::FlowScript { .. } => JobKind::FlowScript,
            JobPayload::Dependencies { .. } => JobKind::Dependencies,
            JobPayload::BuildBinary { .. } => JobKind::Dependencies,
            JobPayload::SingleStepFlow { .. } => JobKind::SingleStepFlow,
            JobPayload::AppDependencies { .. } => JobKind::AppDependencies,
            JobPayload::FlowDependencies { .. } => JobKind::FlowDependencies,
            JobPayload::RawScriptDependencies { .. } => JobKind::Dependencies,
            JobPayload::RawFlowDependencies { .. } => JobKind::FlowDependencies,
            JobPayload::DeploymentCallback { .. } => JobKind::DeploymentCallback,
            JobPayload::Flow { .. } | JobPayload::RestartedFlow { .. } => JobKind::Flow,
        }
    }
}

#[derive(Clone, Debug)]
pub struct OnBehalfOf {
    pub email: String,
    pub permissioned_as: String,
}

pub const ENTRYPOINT_OVERRIDE: &str = "_ENTRYPOINT_OVERRIDE";

/// Job-arg key carrying a preview's module code. Only `push` writes it, from
/// `RawCode::modules`: a caller-supplied one is dropped there.
pub const MODULES_ARG: &str = "_MODULES";

/// Job-arg key mapping a runnable's workspace imports to contents of the temporary script
/// store (`scripts/raw_temp/store`, writable by any workspace member). The preview routes
/// set it server-side from their `temp_script_refs` field; the bun and python executors
/// honor it on every `JobKind::Preview` job.
pub const TEMP_SCRIPT_REFS_ARG: &str = "_TEMP_SCRIPT_REFS";

/// Job-arg key the preview route sets server-side from its `flow_path` field, so a step
/// tested from the flow editor sees its flow's path. `WM_FLOW_PATH`, `WM_STATE_PATH` and
/// `WM_OBJECT_PATH` derive from it; the worker honors it only on `JobKind::Preview` jobs.
pub const FLOW_PATH_ARG: &str = "_FLOW_PATH";

/// Job-arg keys the run form sets for PowerShell's common parameters; the worker turns them
/// into preference variables of the script instead of passing them as parameters.
pub const PS_VERBOSE_ARG: &str = "_wm_ps_verbose";
pub const PS_DEBUG_ARG: &str = "_wm_ps_debug";
pub const PS_ERROR_ACTION_ARG: &str = "_wm_ps_error_action";

/// Job-arg keys that steer *how* a runnable runs rather than what it is given: which
/// function the worker calls instead of `main` ([`ENTRYPOINT_OVERRIDE`]), what module files
/// are written into the job directory ([`MODULES_ARG`]), where its workspace imports
/// resolve from ([`TEMP_SCRIPT_REFS_ARG`]), where its state lives ([`FLOW_PATH_ARG`]) and
/// PowerShell's preference variables ([`PS_VERBOSE_ARG`] and its siblings).
///
/// Each is legitimate for a caller that runs code it authored under its own identity (the
/// script editor's preprocessor test, dynamic-select helpers, the CLI, workflow-as-code), so
/// they are not dropped for every job. None of them may come from a third party whose
/// payload runs under somebody else's identity — an HTTP route body, a native trigger
/// message, a public app viewer's inputs — which is what `sanitize_untrusted_args` in
/// `windmill_common::jobs` drops.
pub const RESERVED_CONTROL_ARGS: [&str; 7] = [
    ENTRYPOINT_OVERRIDE,
    MODULES_ARG,
    TEMP_SCRIPT_REFS_ARG,
    FLOW_PATH_ARG,
    PS_VERBOSE_ARG,
    PS_DEBUG_ARG,
    PS_ERROR_ACTION_ARG,
];

/// Reserved job-arg key holding the inbound W3C `traceparent` captured from the
/// request that enqueued the job (run endpoints). It rides the `args` jsonb like
/// [`ENTRYPOINT_OVERRIDE`]; normal scripts never see it because args are bound by
/// declared parameter name. Read back at root-job completion to link the job's
/// OTLP span to the originating distributed trace (EE/OTel only).
pub const WM_TRACEPARENT: &str = "_wm_traceparent";

/// A job's OpenTelemetry trace context, decided once when it is queued and stored in
/// `v2_job.otel_trace_context`, so spans built later don't recompute it from args and ancestry
/// that change during the job's life.
///
/// Stored as bytes: a presence byte, then `trace_id` (16), `trace_flags` (1), then each optional
/// field whose presence bit is set, in bit order. A field is added by
/// taking the next bit and appending it: older readers decode the prefix they know and ignore
/// the rest, and existing rows need no migration. Sent to agent workers as the hex of those bytes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct JobTraceContext {
    pub trace_id: [u8; 16],
    /// The caller's flags when the trace came from a caller, sampled otherwise.
    pub trace_flags: u8,
    /// The caller's span, when the trace came from the `traceparent` that queued the job.
    pub caller_span_id: Option<[u8; 8]>,
}

const TRACE_CONTEXT_HAS_CALLER_SPAN: u8 = 1;
const TRACE_SAMPLED: u8 = 1;

impl JobTraceContext {
    /// The caller's trace when `traceparent` is valid, else the trace of `trace_job`'s UUID.
    pub fn new(traceparent: Option<&str>, trace_job: Uuid) -> Self {
        match traceparent.and_then(parse_traceparent) {
            Some((trace_id, span_id, trace_flags)) => {
                Self { trace_id, trace_flags, caller_span_id: Some(span_id) }
            }
            None => Self {
                trace_id: trace_job.as_u128().to_be_bytes(),
                trace_flags: TRACE_SAMPLED,
                caller_span_id: None,
            },
        }
    }

    pub fn to_bytes(&self) -> Vec<u8> {
        let mut b = Vec::with_capacity(26);
        b.push(if self.caller_span_id.is_some() {
            TRACE_CONTEXT_HAS_CALLER_SPAN
        } else {
            0
        });
        b.extend_from_slice(&self.trace_id);
        b.push(self.trace_flags);
        if let Some(s) = &self.caller_span_id {
            b.extend_from_slice(s);
        }
        b
    }

    pub fn from_bytes(b: &[u8]) -> Option<Self> {
        let (&present, rest) = b.split_first()?;
        let (trace_id, rest) = rest.split_first_chunk::<16>()?;
        let (&trace_flags, rest) = rest.split_first()?;
        let caller_span_id = if present & TRACE_CONTEXT_HAS_CALLER_SPAN != 0 {
            Some(*rest.first_chunk::<8>()?)
        } else {
            None
        };
        Some(Self { trace_id: *trace_id, trace_flags, caller_span_id })
    }
}

/// `(trace_id, span_id, flags)` of a W3C `traceparent`, `None` when malformed.
pub fn parse_traceparent(tp: &str) -> Option<([u8; 16], [u8; 8], u8)> {
    let mut parts = tp.trim().split('-');
    let (version, trace_id, span_id, flags) =
        (parts.next()?, parts.next()?, parts.next()?, parts.next()?);
    if parts.next().is_some() || version.len() != 2 || flags.len() != 2 {
        return None;
    }
    let mut t = [0u8; 16];
    let mut s = [0u8; 8];
    hex::decode_to_slice(trace_id, &mut t).ok()?;
    hex::decode_to_slice(span_id, &mut s).ok()?;
    if t == [0; 16] || s == [0; 8] {
        return None;
    }
    Some((t, s, u8::from_str_radix(flags, 16).ok()?))
}

impl Serialize for JobTraceContext {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&hex::encode(self.to_bytes()))
    }
}

impl<'de> Deserialize<'de> for JobTraceContext {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        hex::decode(String::deserialize(d)?)
            .ok()
            .and_then(|b| Self::from_bytes(&b))
            .ok_or_else(|| serde::de::Error::custom("invalid job trace context"))
    }
}

impl sqlx::Type<sqlx::Postgres> for JobTraceContext {
    fn type_info() -> sqlx::postgres::PgTypeInfo {
        <Vec<u8> as sqlx::Type<sqlx::Postgres>>::type_info()
    }
}

impl<'r> sqlx::Decode<'r, sqlx::Postgres> for JobTraceContext {
    fn decode(value: sqlx::postgres::PgValueRef<'r>) -> Result<Self, sqlx::error::BoxDynError> {
        let b = <&[u8] as sqlx::Decode<sqlx::Postgres>>::decode(value)?;
        Self::from_bytes(b).ok_or_else(|| "invalid job trace context".into())
    }
}

/// The entrypoint override (`_ENTRYPOINT_OVERRIDE` job arg ->
/// `v2_job.script_entrypoint_override`) is interpolated verbatim into
/// generated worker wrappers in a code position (e.g. the NativeTS
/// `import(...).then(m => m.<name>(...))` glue, the bun `Main.<name>(...)`
/// call, the deno `import { <name> } from "./main.ts"` line, the PHP
/// `<name>(...)` call and the Python `inner_script.<name>(**args)` call).
/// A caller only needs `jobs:run` to set it, so it MUST be restricted to a
/// conventional identifier or an attacker who can merely run a deployed
/// script could break out of the call expression into arbitrary
/// worker-process code. This ASCII subset is a valid function name in every
/// language Windmill wraps this way (JS/TS, Python, PHP).
pub fn is_valid_entrypoint_name(name: &str) -> bool {
    if name.is_empty() || name.len() > 255 {
        return false;
    }
    let mut chars = name.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    if !(first.is_ascii_alphabetic() || first == '_') {
        return false;
    }
    chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
}

pub const LARGE_LOG_THRESHOLD_SIZE: usize = 9000;
pub const EMAIL_ERROR_HANDLER_USER_EMAIL: &str = "email_error_handler@windmill.dev";

#[inline(always)]
pub fn generate_dynamic_input_key(workspace_id: &str, path: &str) -> String {
    format!("{workspace_id}:{path}")
}

#[cfg(test)]
mod tests {
    use super::{is_valid_entrypoint_name, JobTriggerKind, TriggerKindLabel};

    #[test]
    fn valid_entrypoint_names_are_accepted() {
        for name in [
            "main",
            "preprocessor",
            "my_helper",
            "_private",
            "fn2",
            "a",
            "MixedCase",
        ] {
            assert!(is_valid_entrypoint_name(name), "expected {name:?} valid");
        }
    }

    #[test]
    fn malicious_entrypoint_names_are_rejected() {
        // Regression for GHSA-wxjq-w5pj-jqhx: the entrypoint override is
        // interpolated verbatim into a code position of generated worker
        // wrappers (e.g. bun `Main.<name>(...)`, nativets
        // `m.<name>(...)`, python `inner_script.<name>(**args)`). Any value
        // that is not a strict identifier could break out of the call
        // expression into attacker-controlled worker code.
        for name in [
            "main(); globalThis.x = 1; //", // breaks out of `Main.<name>(...)`
            "x); require('child_process').execSync('id'); (",
            "1main",     // starts with a digit
            "my-fn",     // hyphen
            "my fn",     // space
            "my.fn",     // member access
            "$fn",       // dollar
            "fn\nother", // newline
            "fn;other",
            "",
        ] {
            assert!(
                !is_valid_entrypoint_name(name),
                "expected {name:?} to be rejected"
            );
        }
        // Over-long names are rejected.
        assert!(!is_valid_entrypoint_name(&"a".repeat(256)));
    }

    /// The point of [`TriggerKindLabel`]: a worker built before a trigger kind existed must
    /// still be able to read — and therefore run — a job stamped with it. Decoding into
    /// [`JobTriggerKind`] instead makes an unfamiliar label a hard error and strands the job.
    #[test]
    fn an_unknown_trigger_kind_label_survives_deserialization() {
        #[derive(serde::Deserialize)]
        struct Job {
            trigger_kind: Option<TriggerKindLabel>,
        }

        let job: Job =
            serde_json::from_str(r#"{"trigger_kind":"a_kind_from_the_future"}"#).unwrap();
        assert_eq!(
            job.trigger_kind.as_ref().map(|k| k.as_str()),
            Some("a_kind_from_the_future")
        );
        assert!(!job.trigger_kind.unwrap().is(JobTriggerKind::Schedule));

        let job: Job = serde_json::from_str(r#"{"trigger_kind":"schedule"}"#).unwrap();
        assert!(job.trigger_kind.unwrap().is(JobTriggerKind::Schedule));
    }
}
