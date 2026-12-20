import type { FlowStatusModule, Job, WorkflowStatus } from '$lib/gen'
import type { StateStore } from '$lib/utils'
import type { FlowState } from '../flows/flowState'
import type { resumedStep } from '../flows/testing/iterationRun'

export type ModuleHost = 'workspace' | 'inline' | 'hub'

export type Loop = {
	type: 'loop'
	items: NestedNodes
}

export type Branch = {
	node: Node
	nodeEnd: Node
	type: 'branch'
	items: NestedNodes[]
}

export type GraphItem = Node | Loop | Branch

export type GraphModuleStates = {
	job_id: string
	states: Record<string, GraphModuleState>
}

export type DurationStatus = {
	byJob: Record<string, { created_at?: number; started_at?: number; duration_ms?: number }>
}

export type FlowStatusViewerContext = {
	iterationRequests: Map<string, symbol>
	preferFailedIteration: boolean
	flowState?: FlowState
	resumed: () => ReturnType<typeof resumedStep>
	/** True for a step whose `flowState` entry the viewed run must neither write nor delete. */
	keepStepState?: (stepId: string) => boolean
	watchLoop?: (stepId: string, flowJobId: string, count: number, done: boolean) => () => void
	/** `prefix`: the subflow step ids leading to the run, as `buildPrefix` chains them. */
	suspendStatus: StateStore<Record<string, { nb: number; job: Job; prefix?: string }>>
	hideDownloadInGraph?: boolean
	hideTimeline?: boolean
	hideNodeDefinition?: boolean
	hideJobId?: boolean
	hideDownloadLogs?: boolean
}

export type GraphModuleState = {
	type: FlowStatusModule['type']
	args: any
	logs?: string
	flow_jobs_results?: any
	/** The job containing this group, including an enclosing iteration for nested steps. */
	flow_jobs_owner?: string
	/** Outcome of job_id when it is one member of a loop or parallel step. */
	memberType?: 'Success' | 'Failure' | 'InProgress'
	/** Parallel branches can all be visible in the log tree at once. */
	branchJobs?: Record<string, Pick<GraphModuleState, 'job_id' | 'memberType' | 'args' | 'logs' | 'tag' | 'result'>>
	branchChosen?: number
	result?: any
	tag?: string
	scheduled_for?: Date
	/** Why a `WaitingForExecutor` step is due later: the previous step's sleep, or its own
	 * concurrency limit holding it back (`concurrency_key`). */
	waiting_reason?: 'sleep' | 'concurrency'
	/** On the step waiting for the approval step `step` before it: their run, and how many
	 * approvals it needs. */
	approval_wait?: { job: string; workspace?: string; step: string; required: number }
	/** When its concurrency limit first held the step back. */
	held_since?: string
	concurrency_key?: string
	job_id?: string
	parent_module?: string
	selectedForloop?: string
	selectedForloopIndex?: number
	selectedForLoopSetManually?: boolean
	flow_jobs_success?: (boolean | undefined)[]
	/** A for-loop's per-iteration labels, positionally aligned with `flow_jobs`. */
	flow_jobs_labels?: (string | null)[]
	flow_jobs_duration?: {
		started_at?: (string | undefined)[]
		duration_ms?: (number | undefined)[]
	}
	flow_jobs?: string[]
	/** Linked children keep their whole result. Restarted children keep steps before stepId. */
	childRestarts?: Record<string, { kept: boolean; stepId?: string }>
	iteration_total?: number
	retries?: number
	/** Job ids of the failed attempts, `retries` of them. */
	failed_retries?: string[]
	/** Every attempt of a retried step, the failed ones then the last one, and how each ended. */
	attempt_jobs?: string[]
	attempt_jobs_success?: (boolean | undefined)[]
	/** The attempt picked on the graph; unset follows the last one. */
	selectedAttempt?: string
	duration_ms?: number
	started_at?: number
	suspend_count?: number
	isListJob?: boolean
	skipped?: boolean
	agent_actions?: FlowStatusModule['agent_actions']
	/** Positionally aligned with `agent_actions`: every action gets one entry, so a missing or
	 * `null` entry (a background tool call still running) means it has not finished yet. */
	agent_actions_success?: FlowStatusModule['agent_actions_success']
	script_hash?: string
	workflow_as_code_status?: WorkflowStatus
	/** Kind of the step's own job: `identity` when the worker stood in for the step. */
	job_kind?: Job['job_kind']
}

export type NestedNodes = GraphItem[]

export function isNode(item: GraphItem | NestedNodes | undefined): item is Node {
	return item?.['type'] === 'node'
}

export function isLoop(item: GraphItem | NestedNodes | undefined): item is Loop {
	return item?.['type'] === 'loop'
}

export function isBranch(item: GraphItem | NestedNodes | undefined): item is Branch {
	return item?.['type'] === 'branch'
}
