<script lang="ts">
	import FlowStatusViewerInner from './FlowStatusViewerInner.svelte'
	import type { FlowState } from './flows/flowState'
	import { setContext, untrack } from 'svelte'
	import type { DurationStatus, FlowStatusViewerContext, GraphModuleState } from './graph'
	import { isOwner as loadIsOwner, type StateStore } from '$lib/utils'
	import { userStore } from '$lib/stores'
	import {
		JobService,
		type CompletedJob,
		type FlowModule,
		type FlowNote,
		type FlowValue,
		type Job
	} from '$lib/gen'
	import { useOperatingWorkspace } from '$lib/components/operatingWorkspace.svelte'
	import { resource } from 'runed'
	import { getActiveReplay } from './recording/replay.svelte'
	import { restartOf, resumedStep } from './flows/testing/iterationRun'

	const operatingWorkspace = useOperatingWorkspace()

	interface Props {
		jobId: string
		initialJob?: Job | undefined
		workspaceId?: string | undefined
		flowState?: FlowState
		/** True for a step whose `flowState` entry this run must neither write nor delete: the
		 * flow editor holds the result of a step tested alone there. */
		keepStepState?: (stepId: string) => boolean
		watchLoop?: FlowStatusViewerContext['watchLoop']
		selectedJobStep?: string | undefined
		hideFlowResult?: boolean
		hideTimeline?: boolean
		hideDownloadInGraph?: boolean
		hideNodeDefinition?: boolean
		hideJobId?: boolean
		hideDownloadLogs?: boolean
		rightColumnSelect?: 'timeline' | 'node_status' | 'node_definition' | 'user_states'
		isOwner?: boolean
		wideResults?: boolean
		inspectRun?: boolean
		localModuleStates?: Record<string, GraphModuleState>
		/** Cached subflow definitions, keyed by graph node id (subflow step id, with
		 * `subflow:` prefix for nested subflows). Populated as the user expands a
		 * subflow in the graph. Bindable so callers can use it to walk inside
		 * subflows (e.g. for nested-restart path-finding). */
		expandedSubflows?: Record<string, { modules: FlowModule[]; groups?: any[] }>
		localDurationStatuses?: Record<string, DurationStatus>
		job?: Job | undefined
		render?: boolean
		suspendStatus?: StateStore<Record<string, { job: Job; nb: number }>>
		customUi?: {
			tagLabel?: string | undefined
		}
		onStart?: () => void
		onJobsLoaded?: ({ job, force }: { job: Job; force: boolean }) => void
		onDone?: ({ job }: { job: CompletedJob }) => void
		showLogsWithResult?: boolean
		streamStepLogs?: boolean
		notes?: FlowNote[]
		groups?: FlowValue['groups']
		/** Size the graph and its details panel to the parent's height instead of their fixed
		 * 1200px. The parent must be a flex column with a definite height. */
		fillHeight?: boolean
		/** Drop the Graph / Logs / Details / Assets strip, leaving only the graph. */
		hideRunTabs?: boolean
		/** Let the details panel be closed, leaving the graph the full width until a step is
		 * selected again. */
		closableDetails?: boolean
	}

	let {
		jobId,
		initialJob = undefined,
		workspaceId = undefined,
		flowState = $bindable({}),
		keepStepState = undefined,
		watchLoop,
		selectedJobStep = $bindable(undefined),
		hideFlowResult = false,
		hideTimeline = false,
		hideDownloadInGraph = false,
		hideNodeDefinition = false,
		hideJobId = false,
		hideDownloadLogs = false,
		rightColumnSelect = $bindable('timeline'),
		isOwner = $bindable(false),
		wideResults = false,
		inspectRun = false,
		localModuleStates = $bindable({}),
		// `$bindable({})` is the right shape for this prop despite CLAUDE.md's
		// general guidance against `$bindable(default_value)`: that rule targets
		// props where `undefined` has distinct semantics from "empty default".
		// For a Map-typed cache populated by the inner component, callers that
		// don't bind it should still see a usable empty map (the inner writes to
		// it when the user expands a subflow). Without the `{}` default, those
		// callers would crash at write time. Same reasoning applies to the
		// pre-existing `localModuleStates`/`localDurationStatuses` bindables.
		expandedSubflows = $bindable({}),
		localDurationStatuses = $bindable({}),
		job = $bindable(undefined),
		render = true,
		suspendStatus = $bindable({ val: {} }),
		customUi,
		onStart,
		onJobsLoaded,
		onDone,
		showLogsWithResult = false,
		streamStepLogs = false,
		notes: notesProp = undefined,
		groups: groupsProp = undefined,
		fillHeight = false,
		hideRunTabs = false,
		closableDetails = false
	}: Props = $props()

	let lastJobId: string = untrack(() => jobId)

	type Refresh = (clear: boolean, root?: string) => Promise<void>
	const globalRefreshes = new Map<string, Set<Refresh>>()

	// Only the selected loop child loads. Compare against the source to identify the others.
	// The editor's hidden viewer already has this information in its test session.
	const restart = $derived(restartOf(job))
	const loopSource = resource(
		() => {
			if (!render || getActiveReplay() || !restart?.failed_only) return
			const step = job?.raw_flow?.modules.find((m) => m.id === restart?.step_id)
			if (step?.value.type === 'forloopflow') return restart.flow_job_id
		},
		async (id) => {
			const workspace = job?.workspace_id ?? workspaceId ?? $operatingWorkspace
			if (!id || !workspace) return
			return JobService.getJob({ workspace, id, noLogs: true, noCode: true }).catch(() => undefined)
		}
	)
	const resumed = $derived.by(() => {
		const source = loopSource.current
		const jobs =
			source?.id === restart?.flow_job_id
				? source?.flow_status?.modules.find((m) => m.id === restart?.step_id)?.flow_jobs
				: undefined
		return resumedStep(job, jobs, localModuleStates)
	})

	const iterationRequests = new Map<string, symbol>()
	setContext<FlowStatusViewerContext>('FlowStatusViewer', {
		iterationRequests,
		preferFailedIteration: untrack(() => inspectRun || !!watchLoop),
		flowState,
		resumed: () => resumed,
		keepStepState: (stepId) => keepStepState?.(stepId) ?? false,
		watchLoop: untrack(() => watchLoop),
		suspendStatus,
		hideDownloadInGraph: untrack(() => hideDownloadInGraph),
		hideNodeDefinition: untrack(() => hideNodeDefinition),
		hideTimeline: untrack(() => hideTimeline),
		hideJobId: untrack(() => hideJobId),
		hideDownloadLogs: untrack(() => hideDownloadLogs)
	})

	function loadOwner(path: string) {
		isOwner = loadIsOwner(path, $userStore!, workspaceId ?? $operatingWorkspace!)
	}

	async function updateJobId() {
		if (jobId !== lastJobId) {
			console.log('updateJobId 3', jobId)
			lastJobId = jobId
			suspendStatus.val = {}
			globalRefreshes.clear()
			iterationRequests.clear()
			for (let key in localModuleStates) if (!keepStepState?.(key)) delete flowState[key]
			localDurationStatuses = {}
			localModuleStates = {}
			// Reset the subflow definition cache too — a new run can reference
			// different subflow versions; stale entries would confuse nested
			// restart path-finding.
			expandedSubflows = {}
		}
	}

	let lastScriptPath: string | undefined = $state(undefined)

	$effect.pre(() => {
		jobId
		untrack(() => {
			jobId && updateJobId()
		})
	})

	let refreshGlobal = async (moduleId: string, clear: boolean, root: string) => {
		const callbacks = globalRefreshes.get(moduleId)
		if (callbacks) await Promise.all(Array.from(callbacks, (refresh) => refresh(clear, root)))
	}

	function updateGlobalRefresh(moduleId: string, update: Refresh) {
		const callbacks = globalRefreshes.get(moduleId) ?? new Set<Refresh>()
		globalRefreshes.set(moduleId, callbacks)
		callbacks.add(update)
		return () => {
			callbacks.delete(update)
			if (!callbacks.size && globalRefreshes.get(moduleId) === callbacks) globalRefreshes.delete(moduleId)
		}
	}

	let storedToolCallJobs: Record<string, Job> = $state({})
	let toolCallIndicesToLoad: string[] = $state([])

	let inner: FlowStatusViewerInner | undefined = $state(undefined)
	export function inspectFailure() {
		return inner?.inspectFailure()
	}

	/** Selects a step in the graph, as a click on its node does. */
	export function selectStep(id: string) {
		inner?.selectStep(id)
	}

	/** Shows another iteration of a loop, as the iteration picker on its node does. */
	export function selectIteration(
		detail:
			| { id: string; index: number; manuallySet: true; moduleId: string }
			| { manuallySet: false; moduleId: string }
	) {
		return inner?.selectIteration(detail)
	}
</script>

{#key jobId}
	<FlowStatusViewerInner
		bind:this={inner}
		onJobsLoaded={({ job, force }) => {
			if (job.script_path != lastScriptPath && job.script_path) {
				lastScriptPath = job.script_path
				loadOwner(lastScriptPath ?? '')
			}
			onJobsLoaded?.({ job, force })
		}}
		globalModuleStates={[]}
		bind:localModuleStates
		bind:expandedSubflows
		bind:selectedNode={selectedJobStep}
		bind:localDurationStatuses
		{onStart}
		{onDone}
		bind:job
		{initialJob}
		{jobId}
		{workspaceId}
		{wideResults}
		{inspectRun}
		bind:rightColumnSelect
		{render}
		{customUi}
		graphTabOpen={!streamStepLogs}
		isNodeSelected={true}
		{refreshGlobal}
		{updateGlobalRefresh}
		toolCallStore={{
			getStoredToolCallJob: (storeKey: string) => storedToolCallJobs[storeKey],
			setStoredToolCallJob: (storeKey: string, job: Job) => {
				storedToolCallJobs[storeKey] = job
			},
			getLocalToolCallJobs: (prefix: string) => {
				// we return a map from tool call index to job
				// to do so, we filter the storedToolCallJobs object by the prefix and we make sure what's left in the key is a tool call index: 2 part of format agentModuleId-toolCallIndex
				// and not a further nested tool call index
				return Object.fromEntries(
					Object.entries(storedToolCallJobs)
						.filter(
							([key]) => key.startsWith(prefix) && key.replace(prefix, '').split('-').length === 2
						)
						.map(([key, job]) => [Number(key.replace(prefix, '').split('-').pop()), job])
				)
			},
			isToolCallToBeLoaded: (storeKey: string) => {
				return toolCallIndicesToLoad.includes(storeKey)
			},
			addToolCallToLoad: (storeKey: string) => {
				if (!toolCallIndicesToLoad.includes(storeKey)) {
					toolCallIndicesToLoad.push(storeKey)
				}
			}
		}}
		{showLogsWithResult}
		{hideFlowResult}
		notes={notesProp}
		groups={groupsProp}
		{fillHeight}
		{hideRunTabs}
		{closableDetails}
	/>
{/key}
