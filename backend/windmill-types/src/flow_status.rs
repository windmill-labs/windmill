use std::collections::HashMap;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::flows::{FlowValue, Suspend};

const MINUTES: Duration = Duration::from_secs(60);
const HOURS: Duration = MINUTES.saturating_mul(60);

pub const MAX_RETRY_ATTEMPTS: u32 = u32::MAX;
pub const MAX_RETRY_INTERVAL: Duration = HOURS.saturating_mul(6);

pub fn is_retry_default(v: &RetryStatus) -> bool {
    v.fail_count == 0 && v.failed_jobs.is_empty()
}

#[derive(Serialize, Deserialize, Debug, Clone)]
pub struct FlowStatus {
    pub step: i32,
    pub modules: Vec<FlowStatusModule>,
    pub failure_module: Box<FlowStatusModuleWParent>,
    pub preprocessor_module: Option<FlowStatusModule>,

    #[serde(skip_serializing_if = "HashMap::is_empty")]
    #[serde(default)]
    pub user_states: HashMap<String, serde_json::Value>,
    #[serde(default)]
    pub cleanup_module: FlowCleanupModule,
    #[serde(default)]
    #[serde(skip_serializing_if = "is_retry_default")]
    pub retry: RetryStatus,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub approval_conditions: Option<ApprovalConditions>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub restarted_from: Option<RestartedFrom>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub stream_job: Option<Uuid>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub chat_input_enabled: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub memory_id: Option<Uuid>,
    /// Set at push on a branch/loop sub-flow whose enclosing flow had no `flow_env`, own or
    /// inherited, so the worker can skip the ancestor walk for it. `false` only means unknown:
    /// the worker then walks the ancestors as usual.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub no_inherited_flow_env: bool,
    /// On a root flow: the steps, at any depth, that failed and that the flow went past
    /// because of `continue_on_error` or a `trycatch` step. Capped at `MAX_CONTINUED_ON_ERROR` entries.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub continued_on_error: Vec<ContinuedOnError>,
    /// In a flow test run: deployed subflow path -> the flow value with the test's overrides
    /// applied, run as a preview in place of the deployed subflow. Only the flow test route
    /// writes it, and the worker passes it on only to flows that are part of the same test run:
    /// a deployed subflow left as is, which may run as someone else, never gets it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub test_subflows: Option<HashMap<String, serde_json::Value>>,
}

pub const MAX_CONTINUED_ON_ERROR: i32 = 100;

#[derive(Serialize, Deserialize, Debug, Clone)]
pub struct ContinuedOnError {
    pub id: String,
    pub job: Uuid,
    /// The error was handled by the `catch` of the `trycatch` step `id`, whose failed `try` is
    /// `job`, rather than passed over by `continue_on_error`.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub caught: bool,
}

#[derive(Serialize, Deserialize, Debug, Clone, Default)]
#[serde(default)]
pub struct RetryStatus {
    pub fail_count: u32,
    pub failed_jobs: Vec<Uuid>,
}

#[derive(Serialize, Deserialize, Debug, Clone, Default)]
#[serde(default)]
pub struct ApprovalConditions {
    pub user_auth_required: bool,
    pub user_groups_required: Vec<String>,
    pub self_approval_disabled: bool,
}

#[derive(Serialize, Deserialize, Debug, Clone, Default)]
#[serde(default)]
pub struct RestartedFrom {
    pub flow_job_id: Uuid,
    pub step_id: String,
    pub branch_or_iteration_n: Option<usize>,
    pub flow_version: Option<i64>,
    /// For BranchOne nested restart: the branch that was chosen in the original run.
    /// Used to lock the branch evaluation so the same path is taken on restart.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub branch_chosen: Option<BranchChosen>,
    /// When Some, the worker should spawn the child for `step_id` as a `RestartedFlow`
    /// against `nested.flow_job_id` instead of fresh-launching it. The child's own
    /// `restarted_from` becomes `*nested`, propagating any further levels of nesting.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub nested: Option<Box<RestartedFrom>>,
    /// For a parallel ForLoop / BranchAll at `step_id`: keep the iterations (branches) that
    /// succeeded and rerun only the others, each in its original slot.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub failed_only: bool,
    /// With `failed_only`: resume each failed iteration at the step where it failed, keeping
    /// the steps before it, rather than rerunning it from its first step.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub from_failed_step: bool,
}

#[derive(Serialize, Deserialize, Debug, Clone)]
pub struct Iterator {
    pub index: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub itered: Option<Vec<Box<serde_json::value::RawValue>>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub itered_len: Option<usize>,
    /// The loop's `failure_threshold`, evaluated once when the loop starts.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub failure_threshold: Option<u32>,
}

#[derive(Serialize, Deserialize, Debug, Clone)]
pub struct BranchAllStatus {
    pub branch: usize,
    pub len: usize,
}

#[derive(Serialize, Deserialize, Debug, Clone)]
#[serde(
    tag = "type",
    rename_all(serialize = "lowercase", deserialize = "lowercase")
)]
pub enum BranchChosen {
    Default,
    Branch { branch: usize },
}

#[derive(Serialize, Deserialize, Debug, Clone)]
pub struct Approval {
    pub resume_id: u16,
    pub approver: String,
    /// Kept on the step because the resume rows that also record it are deleted with the run.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub approved_at: Option<chrono::DateTime<chrono::Utc>>,
    /// False for a rejection the flow continued past (`continue_on_disapprove_timeout`): the
    /// step succeeds and lists who rejected it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub approved: Option<bool>,
}

#[derive(Serialize, Deserialize, Debug, Clone)]
pub struct FlowStatusModuleWParent {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub parent_module: Option<String>,
    #[serde(flatten)]
    pub module_status: FlowStatusModule,
}

#[derive(Serialize, Deserialize, Debug, Clone, Default)]
pub struct FlowCleanupModule {
    #[serde(default)]
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub flow_jobs_to_clean: Vec<Uuid>,
    #[serde(default)]
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub flow_jobs_to_schedule_clean: Vec<FlowJobScheduledClean>,
}

#[derive(Serialize, Deserialize, Debug, Clone)]
pub struct FlowJobScheduledClean {
    pub id: Uuid,
    pub delete_after_secs: i32,
}

#[derive(Deserialize, Serialize, Debug, Clone)]
pub struct FlowJobsDuration {
    pub started_at: Vec<Option<chrono::DateTime<chrono::Utc>>>,
    pub duration_ms: Vec<Option<i64>>,
}

impl FlowJobsDuration {
    pub fn set(&mut self, position: Option<usize>, value: &Option<FlowJobDuration>) {
        if let Some(position) = position {
            if position >= self.started_at.len()
                || position >= self.duration_ms.len()
                || value.is_none()
            {
                return;
            }
            let value = value.clone().unwrap();
            self.started_at[position] = Some(value.started_at);
            self.duration_ms[position] = Some(value.duration_ms);
        }
    }

    pub fn push(&mut self, value: &Option<FlowJobDuration>) {
        self.started_at.push(value.as_ref().map(|x| x.started_at));
        self.duration_ms.push(value.as_ref().map(|x| x.duration_ms));
    }

    pub fn new(n: usize) -> Self {
        Self { started_at: vec![None; n], duration_ms: vec![None; n] }
    }

    pub fn truncate(&mut self, n: usize) {
        self.started_at.truncate(n);
        self.duration_ms.truncate(n);
    }
}

#[derive(Deserialize, Serialize, Debug, Clone)]
pub struct FlowJobDuration {
    pub started_at: chrono::DateTime<chrono::Utc>,
    pub duration_ms: i64,
}

#[derive(Deserialize)]
struct UntaggedFlowStatusModule {
    #[serde(rename = "type")]
    type_: String,
    id: Option<String>,
    count: Option<u16>,
    home: Option<HomeListing>,
    progress: Option<u8>,
    job: Option<Uuid>,
    iterator: Option<Iterator>,
    flow_jobs: Option<Vec<Uuid>>,
    flow_jobs_success: Option<Vec<Option<bool>>>,
    flow_jobs_duration: Option<FlowJobsDuration>,
    flow_jobs_labels: Option<Vec<Option<String>>>,
    branch_chosen: Option<BranchChosen>,
    caught_job: Option<Uuid>,
    uncatchable: Option<bool>,
    branchall: Option<BranchAllStatus>,
    parallel: Option<bool>,
    while_loop: Option<bool>,
    approvers: Option<Vec<Approval>>,
    failed_retries: Option<Vec<Uuid>>,
    skipped: Option<bool>,
    agent_actions: Option<Vec<AgentAction>>,
    agent_actions_success: Option<Vec<Option<bool>>>,
}

#[derive(Serialize, Deserialize, Debug, Clone)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum AgentAction {
    ToolCall {
        job_id: uuid::Uuid,
        function_name: String,
        module_id: String,
    },
    McpToolCall {
        call_id: uuid::Uuid,
        function_name: String,
        resource_path: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        arguments: Option<serde_json::Value>,
    },
    Message {},
    WebSearch {},
    /// The agent is parked until someone approves or rejects these calls of tools that require
    /// it; it is answered once its `agent_actions_success` entry is written. `call_id` is the
    /// first call's, and names the request.
    Approval {
        call_id: String,
        calls: Vec<ApprovalCall>,
        expires_at: chrono::DateTime<chrono::Utc>,
    },
    /// The agent is parked until someone answers its question, the same way.
    Question {
        call_id: String,
        question: String,
        /// Answers the model proposes; a free-text answer is always possible.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        choices: Vec<String>,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        multi_select: bool,
        expires_at: chrono::DateTime<chrono::Utc>,
    },
}

#[derive(Serialize, Deserialize, Debug, Clone)]
pub struct HomeListing {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub step_summary: Option<String>,
}

#[derive(Serialize, Deserialize, Debug, Clone)]
pub struct ApprovalCall {
    pub function_name: String,
    pub arguments: serde_json::Value,
}

#[derive(Serialize, Debug, Clone)]
#[serde(tag = "type")]
pub enum FlowStatusModule {
    WaitingForPriorSteps {
        id: String,
    },
    WaitingForEvents {
        id: String,
        count: u16,
        job: Uuid,
        /// Set while waiting on an approval step with `show_on_home`, so the Home list of
        /// approvals reads it here rather than in each run's flow definition.
        #[serde(skip_serializing_if = "Option::is_none")]
        home: Option<HomeListing>,
    },
    WaitingForExecutor {
        id: String,
        job: Uuid,
    },
    InProgress {
        id: String,
        job: Uuid,
        #[serde(skip_serializing_if = "Option::is_none")]
        progress: Option<u8>,
        #[serde(skip_serializing_if = "Option::is_none")]
        iterator: Option<Iterator>,
        #[serde(skip_serializing_if = "Option::is_none")]
        flow_jobs: Option<Vec<Uuid>>,
        #[serde(skip_serializing_if = "Option::is_none")]
        flow_jobs_success: Option<Vec<Option<bool>>>,
        #[serde(skip_serializing_if = "Option::is_none")]
        flow_jobs_duration: Option<FlowJobsDuration>,
        #[serde(skip_serializing_if = "Option::is_none")]
        flow_jobs_labels: Option<Vec<Option<String>>>,
        #[serde(skip_serializing_if = "Option::is_none")]
        branch_chosen: Option<BranchChosen>,
        /// On a `trycatch` step whose `catch` was started: the job of the `try` that failed.
        #[serde(skip_serializing_if = "Option::is_none")]
        caught_job: Option<Uuid>,
        /// An iteration or branch of this step failed on a worker crash, an out of memory kill or
        /// a cancel, which no enclosing `trycatch` may handle. The iteration that completes the
        /// step is often another one, so it is kept here.
        #[serde(skip_serializing_if = "std::ops::Not::not")]
        uncatchable: bool,
        #[serde(skip_serializing_if = "Option::is_none")]
        branchall: Option<BranchAllStatus>,
        #[serde(skip_serializing_if = "std::ops::Not::not")]
        parallel: bool,
        #[serde(skip_serializing_if = "std::ops::Not::not")]
        while_loop: bool,
        #[serde(skip_serializing_if = "Option::is_none")]
        agent_actions: Option<Vec<AgentAction>>,
        #[serde(skip_serializing_if = "Option::is_none")]
        agent_actions_success: Option<Vec<Option<bool>>>,
    },
    Success {
        id: String,
        job: Uuid,
        #[serde(skip_serializing_if = "Option::is_none")]
        flow_jobs: Option<Vec<Uuid>>,
        #[serde(skip_serializing_if = "Option::is_none")]
        flow_jobs_success: Option<Vec<Option<bool>>>,
        #[serde(skip_serializing_if = "Option::is_none")]
        flow_jobs_duration: Option<FlowJobsDuration>,
        #[serde(skip_serializing_if = "Option::is_none")]
        flow_jobs_labels: Option<Vec<Option<String>>>,
        #[serde(skip_serializing_if = "Option::is_none")]
        branch_chosen: Option<BranchChosen>,
        #[serde(skip_serializing_if = "Option::is_none")]
        caught_job: Option<Uuid>,
        #[serde(default)]
        #[serde(skip_serializing_if = "Vec::is_empty")]
        approvers: Vec<Approval>,
        #[serde(skip_serializing_if = "Vec::is_empty")]
        failed_retries: Vec<Uuid>,
        skipped: bool,
        #[serde(skip_serializing_if = "Option::is_none")]
        agent_actions: Option<Vec<AgentAction>>,
        #[serde(skip_serializing_if = "Option::is_none")]
        agent_actions_success: Option<Vec<Option<bool>>>,
    },
    Failure {
        id: String,
        job: Uuid,
        #[serde(skip_serializing_if = "Option::is_none")]
        flow_jobs: Option<Vec<Uuid>>,
        #[serde(skip_serializing_if = "Option::is_none")]
        flow_jobs_success: Option<Vec<Option<bool>>>,
        #[serde(skip_serializing_if = "Option::is_none")]
        flow_jobs_duration: Option<FlowJobsDuration>,
        #[serde(skip_serializing_if = "Option::is_none")]
        flow_jobs_labels: Option<Vec<Option<String>>>,
        #[serde(skip_serializing_if = "Option::is_none")]
        branch_chosen: Option<BranchChosen>,
        #[serde(skip_serializing_if = "Option::is_none")]
        caught_job: Option<Uuid>,
        /// The step failed on a worker crash, an out of memory kill or a cancel, which no
        /// enclosing `trycatch` may handle. Kept for the flow's failure module, which runs before the parent hears of it.
        #[serde(skip_serializing_if = "std::ops::Not::not")]
        uncatchable: bool,
        #[serde(skip_serializing_if = "Vec::is_empty")]
        failed_retries: Vec<Uuid>,
        #[serde(skip_serializing_if = "Option::is_none")]
        agent_actions: Option<Vec<AgentAction>>,
        #[serde(skip_serializing_if = "Option::is_none")]
        agent_actions_success: Option<Vec<Option<bool>>>,
    },
}

impl<'de> Deserialize<'de> for FlowStatusModule {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        let untagged: UntaggedFlowStatusModule =
            UntaggedFlowStatusModule::deserialize(deserializer)?;

        match untagged.type_.as_str() {
            "WaitingForPriorSteps" => Ok(FlowStatusModule::WaitingForPriorSteps {
                id: untagged
                    .id
                    .ok_or_else(|| serde::de::Error::missing_field("id"))?,
            }),
            "WaitingForEvents" => Ok(FlowStatusModule::WaitingForEvents {
                id: untagged
                    .id
                    .ok_or_else(|| serde::de::Error::missing_field("id"))?,
                count: untagged
                    .count
                    .ok_or_else(|| serde::de::Error::missing_field("count"))?,
                job: untagged
                    .job
                    .ok_or_else(|| serde::de::Error::missing_field("job"))?,
                home: untagged.home,
            }),
            "WaitingForExecutor" => Ok(FlowStatusModule::WaitingForExecutor {
                id: untagged
                    .id
                    .ok_or_else(|| serde::de::Error::missing_field("id"))?,
                job: untagged
                    .job
                    .ok_or_else(|| serde::de::Error::missing_field("job"))?,
            }),
            "InProgress" => Ok(FlowStatusModule::InProgress {
                id: untagged
                    .id
                    .ok_or_else(|| serde::de::Error::missing_field("id"))?,
                job: untagged
                    .job
                    .ok_or_else(|| serde::de::Error::missing_field("job"))?,
                iterator: untagged.iterator,
                flow_jobs: untagged.flow_jobs,
                flow_jobs_success: untagged.flow_jobs_success,
                flow_jobs_duration: untagged.flow_jobs_duration,
                flow_jobs_labels: untagged.flow_jobs_labels,
                branch_chosen: untagged.branch_chosen,
                caught_job: untagged.caught_job,
                uncatchable: untagged.uncatchable.unwrap_or(false),
                branchall: untagged.branchall,
                parallel: untagged.parallel.unwrap_or(false),
                while_loop: untagged.while_loop.unwrap_or(false),
                progress: untagged.progress,
                agent_actions: untagged.agent_actions,
                agent_actions_success: untagged.agent_actions_success,
            }),
            "Success" => Ok(FlowStatusModule::Success {
                id: untagged
                    .id
                    .ok_or_else(|| serde::de::Error::missing_field("id"))?,
                job: untagged
                    .job
                    .ok_or_else(|| serde::de::Error::missing_field("job"))?,
                flow_jobs: untagged.flow_jobs,
                flow_jobs_success: untagged.flow_jobs_success,
                flow_jobs_duration: untagged.flow_jobs_duration,
                flow_jobs_labels: untagged.flow_jobs_labels,
                branch_chosen: untagged.branch_chosen,
                caught_job: untagged.caught_job,
                approvers: untagged.approvers.unwrap_or_default(),
                failed_retries: untagged.failed_retries.unwrap_or_default(),
                skipped: untagged.skipped.unwrap_or(false),
                agent_actions: untagged.agent_actions,
                agent_actions_success: untagged.agent_actions_success,
            }),
            "Failure" => Ok(FlowStatusModule::Failure {
                id: untagged
                    .id
                    .ok_or_else(|| serde::de::Error::missing_field("id"))?,
                job: untagged
                    .job
                    .ok_or_else(|| serde::de::Error::missing_field("job"))?,
                flow_jobs: untagged.flow_jobs,
                flow_jobs_success: untagged.flow_jobs_success,
                flow_jobs_duration: untagged.flow_jobs_duration,
                flow_jobs_labels: untagged.flow_jobs_labels,
                branch_chosen: untagged.branch_chosen,
                caught_job: untagged.caught_job,
                uncatchable: untagged.uncatchable.unwrap_or(false),
                failed_retries: untagged.failed_retries.unwrap_or_default(),
                agent_actions: untagged.agent_actions,
                agent_actions_success: untagged.agent_actions_success,
            }),
            other => Err(serde::de::Error::unknown_variant(
                other,
                &[
                    "WaitingForPriorSteps",
                    "WaitingForEvents",
                    "WaitingForExecutor",
                    "InProgress",
                    "Success",
                    "Failure",
                ],
            )),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum JobResult {
    SingleJob(Uuid),
    ListJob(Vec<Uuid>),
}

impl FlowStatusModule {
    /// Whether this completed step's suspend gate could block and never opened (it timed out or
    /// was disapproved): `approvers` is written when the gate opens, and is the only record of it
    /// that outlives the run, since its resume_job rows are deleted with its queue row.
    pub fn suspend_gate_never_opened(&self, suspend: Option<&Suspend>) -> bool {
        let Some(suspend) = suspend else {
            return false;
        };
        if suspend.required_events.unwrap_or(0) == 0
            || suspend.continue_on_disapprove_timeout.unwrap_or(false)
        {
            return false;
        }
        matches!(self, FlowStatusModule::Success { skipped: false, approvers, .. } if approvers.is_empty())
    }

    pub fn job(&self) -> Option<Uuid> {
        match self {
            FlowStatusModule::WaitingForPriorSteps { .. } => None,
            FlowStatusModule::WaitingForEvents { job, .. } => Some(*job),
            FlowStatusModule::WaitingForExecutor { job, .. } => Some(*job),
            FlowStatusModule::InProgress { job, .. } => Some(*job),
            FlowStatusModule::Success { job, .. } => Some(*job),
            FlowStatusModule::Failure { job, .. } => Some(*job),
        }
    }

    pub fn flow_jobs(&self) -> Option<Vec<Uuid>> {
        match self {
            FlowStatusModule::InProgress { flow_jobs, .. } => flow_jobs.clone(),
            FlowStatusModule::Success { flow_jobs, .. } => flow_jobs.clone(),
            FlowStatusModule::Failure { flow_jobs, .. } => flow_jobs.clone(),
            _ => None,
        }
    }

    pub fn branch_chosen(&self) -> Option<BranchChosen> {
        match self {
            FlowStatusModule::InProgress { branch_chosen, .. } => branch_chosen.clone(),
            FlowStatusModule::Success { branch_chosen, .. } => branch_chosen.clone(),
            FlowStatusModule::Failure { branch_chosen, .. } => branch_chosen.clone(),
            _ => None,
        }
    }

    pub fn is_uncatchable(&self) -> bool {
        matches!(
            self,
            FlowStatusModule::InProgress { uncatchable: true, .. }
                | FlowStatusModule::Failure { uncatchable: true, .. }
        )
    }

    pub fn caught_job(&self) -> Option<Uuid> {
        match self {
            FlowStatusModule::InProgress { caught_job, .. }
            | FlowStatusModule::Success { caught_job, .. }
            | FlowStatusModule::Failure { caught_job, .. } => *caught_job,
            _ => None,
        }
    }

    pub fn flow_jobs_success(&self) -> Option<Vec<Option<bool>>> {
        match self {
            FlowStatusModule::InProgress { flow_jobs_success, .. } => flow_jobs_success.clone(),
            FlowStatusModule::Success { flow_jobs_success, .. } => flow_jobs_success.clone(),
            FlowStatusModule::Failure { flow_jobs_success, .. } => flow_jobs_success.clone(),
            _ => None,
        }
    }

    pub fn flow_jobs_labels(&self) -> Option<Vec<Option<String>>> {
        match self {
            FlowStatusModule::InProgress { flow_jobs_labels, .. } => flow_jobs_labels.clone(),
            FlowStatusModule::Success { flow_jobs_labels, .. } => flow_jobs_labels.clone(),
            FlowStatusModule::Failure { flow_jobs_labels, .. } => flow_jobs_labels.clone(),
            _ => None,
        }
    }

    pub fn flow_jobs_duration(&self) -> Option<FlowJobsDuration> {
        match self {
            FlowStatusModule::InProgress { flow_jobs_duration, .. } => flow_jobs_duration.clone(),
            FlowStatusModule::Success { flow_jobs_duration, .. } => flow_jobs_duration.clone(),
            FlowStatusModule::Failure { flow_jobs_duration, .. } => flow_jobs_duration.clone(),
            _ => None,
        }
    }

    pub fn job_result(&self) -> Option<JobResult> {
        self.flow_jobs()
            .map(JobResult::ListJob)
            .or_else(|| self.job().map(JobResult::SingleJob))
    }

    pub fn id(&self) -> String {
        match self {
            FlowStatusModule::WaitingForPriorSteps { id, .. } => id.clone(),
            FlowStatusModule::WaitingForEvents { id, .. } => id.clone(),
            FlowStatusModule::WaitingForExecutor { id, .. } => id.clone(),
            FlowStatusModule::InProgress { id, .. } => id.clone(),
            FlowStatusModule::Success { id, .. } => id.clone(),
            FlowStatusModule::Failure { id, .. } => id.clone(),
        }
    }

    pub fn is_failure(&self) -> bool {
        match self {
            FlowStatusModule::Failure { .. } => true,
            _ => false,
        }
    }

    /// For a still-`InProgress` module (a between-steps zombie), whether the module's own
    /// iteration/branch cursor proves it actually reached the end, so the only thing left is
    /// the final state transition (children-success is a separate, DB-side check).
    ///
    /// A serial for-loop / branch-all grows `flow_jobs` one entry at a time, so an all-success
    /// prefix does NOT mean the module finished: the cursor must sit on the last element. Parallel
    /// containers preallocate every child up front, so a full success set is conclusive. While-loops
    /// are never derivable here (continuation depends on a condition evaluated after each iteration,
    /// which a reaped zombie never persisted). Non-`InProgress` modules return false.
    pub fn is_between_steps_complete(&self) -> bool {
        match self {
            FlowStatusModule::InProgress { while_loop: true, .. } => false,
            // Parallel loop/branch-all: all children exist up front, so children-success suffices.
            FlowStatusModule::InProgress { parallel: true, .. } => true,
            FlowStatusModule::InProgress { iterator: Some(it), .. } => {
                let total = it
                    .itered_len
                    .or_else(|| it.itered.as_ref().map(|v| v.len()));
                total.is_some_and(|t| t > 0 && it.index + 1 == t)
            }
            FlowStatusModule::InProgress { branchall: Some(ba), .. } => ba.branch + 1 == ba.len,
            // Single-child leaf / subflow / branch-one: the child ran, nothing else to advance.
            FlowStatusModule::InProgress { .. } => true,
            _ => false,
        }
    }

    pub fn agent_actions(&self) -> Option<Vec<AgentAction>> {
        match self {
            FlowStatusModule::InProgress { agent_actions, .. } => agent_actions.clone(),
            FlowStatusModule::Success { agent_actions, .. } => agent_actions.clone(),
            FlowStatusModule::Failure { agent_actions, .. } => agent_actions.clone(),
            _ => None,
        }
    }

    pub fn agent_actions_success(&self) -> Option<Vec<Option<bool>>> {
        match self {
            FlowStatusModule::InProgress { agent_actions_success, .. } => {
                agent_actions_success.clone()
            }
            FlowStatusModule::Success { agent_actions_success, .. } => {
                agent_actions_success.clone()
            }
            FlowStatusModule::Failure { agent_actions_success, .. } => {
                agent_actions_success.clone()
            }
            _ => None,
        }
    }
}

impl FlowStatus {
    pub fn new(f: &FlowValue) -> Self {
        Self {
            step: if f.preprocessor_module.is_some() {
                -1
            } else {
                0
            },
            approval_conditions: None,
            modules: f
                .modules
                .iter()
                .map(|m| FlowStatusModule::WaitingForPriorSteps { id: m.id.clone() })
                .collect(),
            failure_module: Box::new(FlowStatusModuleWParent {
                parent_module: None,
                module_status: FlowStatusModule::WaitingForPriorSteps {
                    id: f
                        .failure_module
                        .as_ref()
                        .map(|x| x.id.clone())
                        .unwrap_or_else(|| "failure".to_string()),
                },
            }),
            preprocessor_module: if f.preprocessor_module.is_some() {
                Some(FlowStatusModule::WaitingForPriorSteps {
                    id: f.preprocessor_module.as_ref().unwrap().id.clone(),
                })
            } else {
                None
            },
            cleanup_module: FlowCleanupModule {
                flow_jobs_to_clean: vec![],
                flow_jobs_to_schedule_clean: vec![],
            },
            retry: RetryStatus { fail_count: 0, failed_jobs: vec![] },
            restarted_from: None,
            user_states: HashMap::new(),
            stream_job: None,
            chat_input_enabled: f.chat_input_enabled,
            memory_id: None,
            no_inherited_flow_env: false,
            continued_on_error: vec![],
            test_subflows: None,
        }
    }

    /// current module status ... excluding failure_module
    pub fn current_step(&self) -> Option<&FlowStatusModule> {
        let i = usize::try_from(self.step).ok()?;
        self.modules.get(i)
    }

    /// Whether no step has begun executing yet: the preprocessor (if any) and the first
    /// module are both still `WaitingForPriorSteps`. A reaped flow in this state can be
    /// safely re-queued because nothing ran. A preprocessor that is `InProgress` means its
    /// child already ran (only the parent transition was lost), so re-queuing would
    /// re-run the preprocessor and duplicate its side effects.
    pub fn is_not_yet_started(&self) -> bool {
        self.preprocessor_module
            .as_ref()
            .is_none_or(|p| matches!(p, FlowStatusModule::WaitingForPriorSteps { .. }))
            && self
                .modules
                .first()
                .is_some_and(|m| matches!(m, FlowStatusModule::WaitingForPriorSteps { .. }))
    }
}

#[cfg(test)]
mod tests {
    use super::{FlowStatus, FlowStatusModule};

    fn module(json: serde_json::Value) -> FlowStatusModule {
        serde_json::from_value(json).unwrap()
    }

    fn status(json: serde_json::Value) -> FlowStatus {
        serde_json::from_value(json).unwrap()
    }

    #[test]
    fn is_not_yet_started_distinguishes_preprocessor_zombie() {
        let nil = "00000000-0000-0000-0000-000000000000";
        let waiting = serde_json::json!({ "type": "WaitingForPriorSteps", "id": "a" });
        let failure = serde_json::json!({ "type": "WaitingForPriorSteps", "id": "failure" });
        // No preprocessor, first module waiting: genuinely unstarted.
        assert!(status(serde_json::json!({
            "step": 0, "modules": [waiting], "failure_module": failure
        }))
        .is_not_yet_started());
        // First module already InProgress: started.
        assert!(!status(serde_json::json!({
            "step": 0,
            "modules": [{ "type": "InProgress", "id": "a", "job": nil }],
            "failure_module": failure
        }))
        .is_not_yet_started());
        // Preprocessor still waiting, first module waiting: unstarted.
        assert!(status(serde_json::json!({
            "step": -1, "modules": [waiting], "failure_module": failure,
            "preprocessor_module": { "type": "WaitingForPriorSteps", "id": "pre" }
        }))
        .is_not_yet_started());
        // Preprocessor InProgress (its child ran) while modules[0] still waits: a
        // preprocessor zombie, NOT unstarted, so it must not be auto-requeued.
        assert!(!status(serde_json::json!({
            "step": -1, "modules": [waiting], "failure_module": failure,
            "preprocessor_module": { "type": "InProgress", "id": "pre", "job": nil }
        }))
        .is_not_yet_started());
    }

    #[test]
    fn between_steps_complete_serial_loop() {
        // Cursor on the last iteration => complete.
        assert!(module(serde_json::json!({
            "type": "InProgress", "id": "a", "job": "00000000-0000-0000-0000-000000000000",
            "iterator": { "index": 1, "itered_len": 2 }, "flow_jobs": []
        }))
        .is_between_steps_complete());
        // Reaped mid-iteration (iteration 1 of 2 never scheduled) => NOT complete.
        assert!(!module(serde_json::json!({
            "type": "InProgress", "id": "a", "job": "00000000-0000-0000-0000-000000000000",
            "iterator": { "index": 0, "itered_len": 2 }, "flow_jobs": []
        }))
        .is_between_steps_complete());
        // Legacy shape: itered array present, itered_len absent.
        assert!(module(serde_json::json!({
            "type": "InProgress", "id": "a", "job": "00000000-0000-0000-0000-000000000000",
            "iterator": { "index": 1, "itered": ["x", "y"] }
        }))
        .is_between_steps_complete());
    }

    #[test]
    fn between_steps_complete_while_loop_never() {
        assert!(!module(serde_json::json!({
            "type": "InProgress", "id": "a", "job": "00000000-0000-0000-0000-000000000000",
            "while_loop": true, "iterator": { "index": 1, "itered_len": 2 }
        }))
        .is_between_steps_complete());
    }

    #[test]
    fn between_steps_complete_branchall_and_parallel() {
        // Serial branch-all on the last branch => complete; earlier branch => not.
        assert!(module(serde_json::json!({
            "type": "InProgress", "id": "a", "job": "00000000-0000-0000-0000-000000000000",
            "branchall": { "branch": 1, "len": 2 }
        }))
        .is_between_steps_complete());
        assert!(!module(serde_json::json!({
            "type": "InProgress", "id": "a", "job": "00000000-0000-0000-0000-000000000000",
            "branchall": { "branch": 0, "len": 2 }
        }))
        .is_between_steps_complete());
        // Parallel loop: children preallocated, so any cursor is fine (success is checked elsewhere).
        assert!(module(serde_json::json!({
            "type": "InProgress", "id": "a", "job": "00000000-0000-0000-0000-000000000000",
            "parallel": true, "iterator": { "index": 0, "itered_len": 3 }
        }))
        .is_between_steps_complete());
    }

    #[test]
    fn between_steps_complete_leaf_and_non_inprogress() {
        // Single-child leaf: the child ran, nothing to advance.
        assert!(module(serde_json::json!({
            "type": "InProgress", "id": "a", "job": "00000000-0000-0000-0000-000000000000"
        }))
        .is_between_steps_complete());
        // A Success module is not a between-steps zombie.
        assert!(!module(serde_json::json!({
            "type": "Success", "id": "a", "job": "00000000-0000-0000-0000-000000000000",
            "skipped": false
        }))
        .is_between_steps_complete());
    }
}
