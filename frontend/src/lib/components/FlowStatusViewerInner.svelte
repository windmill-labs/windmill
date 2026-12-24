<script lang="ts">
	import { flowFailures } from './flowFailures'
	import { logFeatureUsage } from '$lib/utils/featureUsage'
	import FlowStatusViewerInner from './FlowStatusViewerInner.svelte'

	import {
		type FlowStatusModule,
		type Job,
		JobService,
		type FlowStatus,
		type FlowModuleValue,
		type FlowModule,
		ResourceService,
		type CompletedJob,
		type WorkflowStatus,
		type FlowNote,
		type FlowValue,
		ConcurrencyGroupsService
	} from '$lib/gen'
	import { getDbClockNow } from '$lib/forLater'
	import FlowJobResult from './FlowJobResult.svelte'
	import WorkflowTimeline from './WorkflowTimeline.svelte'
	import DisplayResult from './DisplayResult.svelte'

	import { getContext, setContext, tick, untrack } from 'svelte'
	import { onDestroy } from 'svelte'
	import { Badge, Button, Skeleton, Tab } from './common'
	import Tabs from './common/tabs/Tabs.svelte'
	import { type DurationStatus, type FlowStatusViewerContext, type GraphModuleState } from './graph'
	import ModuleStatus from './ModuleStatus.svelte'
	import {
		clone,
		isScriptPreview,
		msToCompactDuration,
		readFieldsRecursively,
		truncateRev
	} from '$lib/utils'
	import { downloadViaClient, shouldDownloadViaClient } from '$lib/utils/downloadFile'
	import { appendViewToken } from '$lib/viewToken'
	import { apiPath } from '$lib/apiPathParams'
	import JobArgs from './JobArgs.svelte'
	import { ChevronDown, Download, ExternalLink, Hourglass, X } from 'lucide-svelte'
	import { deepEqual } from 'fast-equals'
	import FlowTimeline from './FlowTimeline.svelte'
	import { dfs } from './flows/dfs'
	import { resolveLoadedExpandedSubflowStep } from './flows/expandedSubflowStep'
	import { dfs as dfsPreviousResults } from '$lib/components/flows/previousResults'
	import Alert from './common/alert/Alert.svelte'
	import FlowGraphViewerStep from './FlowGraphViewerStep.svelte'
	import FlowGraphV2 from './graph/FlowGraphV2.svelte'
	import { buildPrefix } from './graph/graphBuilder.svelte'
	import { parseInputArgsAssets } from './assets/lib'
	import FlowLogViewerWrapper from './FlowLogViewerWrapper.svelte'
	import type { FlowGraphAssetContext } from './flows/types'
	import { createState } from '$lib/svelte5Utils.svelte'
	import JobLoader from './JobLoader.svelte'
	import {
		AI_TOOL_CALL_PREFIX,
		AI_TOOL_MESSAGE_PREFIX,
		AI_MCP_TOOL_CALL_PREFIX,
		AI_WEBSEARCH_PREFIX,
		AI_APPROVAL_PREFIX,
		AI_QUESTION_PREFIX,
		getAgentActionStateId,
		getToolCallId
	} from './graph/renderers/nodes/AIToolNode.svelte'
	import JobAssetsViewer from './assets/JobAssetsViewer.svelte'
	import McpToolCallDetails from './McpToolCallDetails.svelte'
	import AgentApprovalRequest from './AgentApprovalRequest.svelte'
	import GfmMarkdown from './GfmMarkdown.svelte'
	import JobOtelTraces from './JobOtelTraces.svelte'
	import JobDetailHeader from './runs/JobDetailHeader.svelte'
	import LogViewer from './LogViewer.svelte'
	import { SelectionManager } from './graph/selectionUtils.svelte'
	import { useThrottle } from 'runed'
	import { Splitpanes, Pane } from 'svelte-splitpanes'
	import { getActiveReplay } from './recording/replay.svelte'
	import { publishLinkedAgentTools } from './flows/flowState'
	import {
		linkedToolsScope,
		releaseLinkedToolsScope,
		retainLinkedToolsScope
	} from './flows/linkedAgentToolsStore.svelte'
	import { useOperatingWorkspace } from '$lib/components/operatingWorkspace.svelte'
	import { AGENT_STEP_ID, agentStepLabel } from './flows/conversations/agentEditorChat'

	const operatingWorkspace = useOperatingWorkspace()

	let {
		flowState: flowStateStore,
		suspendStatus,
		hideDownloadInGraph,
		hideTimeline,
		hideNodeDefinition,
		hideDownloadLogs
	} = getContext<FlowStatusViewerContext>('FlowStatusViewer')

	interface Props {
		jobId: string
		initialJob?: Job | undefined
		workspaceId?: string | undefined
		flowJobIds?:
			| {
					moduleId: string
					flowJobs: string[]
					flowJobsSuccess: (boolean | undefined)[]
					flowJobsLabels?: (string | null)[]
					flowJobsDuration:
						| {
								started_at?: (string | undefined)[]
								duration_ms?: (number | undefined)[]
						  }
						| undefined
					length: number
					branchall?: boolean
			  }
			| undefined
		//only useful when forloops are optimized and the job doesn't contain the mod id anymore
		innerModule?: FlowModuleValue | undefined
		render?: boolean
		selectedNode?: string | undefined
		/** Job of the node selected in the root viewer's graph. Nested viewers have no
		 * selectedNode of their own, so this is how a step inside a subflow, loop or retry
		 * knows it is selected and must stream its logs. */
		selectedJobId?: string | undefined
		globalModuleStates: Record<string, GraphModuleState>[]
		globalDurationStatuses?: Record<string, DurationStatus>[]
		isSelectedBranch?: boolean
		isSubflow?: boolean
		reducedPolling?: boolean
		wideResults?: boolean
		topModuleStates?: Record<string, GraphModuleState>
		workspace?: string | undefined
		prefix?: string | undefined
		subflowParentsGlobalModuleStates?: Record<string, GraphModuleState>[]
		subflowParentsDurationStatuses?: Record<string, DurationStatus>[]
		isForloopSelected?: boolean
		updateRecursiveRefreshFn?: (jobId: string, updateFn: (clear, root) => Promise<void>) => void
		refreshGlobal: (moduleId: string, clear: boolean, root: string) => Promise<void>
		updateGlobalRefresh: (moduleId: string, updateFn: (clear, root) => Promise<void>) => void
		job?: (Job & { result_stream?: string }) | undefined
		rightColumnSelect?: 'timeline' | 'node_status' | 'node_definition' | 'user_states' | 'tracing'
		localModuleStates?: Record<string, GraphModuleState>
		expandedSubflows?: Record<string, { modules: FlowModule[]; groups?: any[] }>
		localDurationStatuses?: Record<string, DurationStatus>
		onResultStreamUpdate?: ({
			jobId,
			result_stream
		}: {
			jobId: string
			result_stream?: string
		}) => void
		customUi?: {
			tagLabel?: string | undefined
		}
		graphTabOpen: boolean
		isNodeSelected: boolean
		loadExtraLogs?: (logs: string) => void
		onStart?: () => void
		onJobsLoaded?: ({ job, force }: { job: Job; force: boolean }) => void
		onDone?: ({ job }: { job: CompletedJob }) => void
		toolCallStore?: {
			getStoredToolCallJob: (storeKey: string) => Job | undefined
			setStoredToolCallJob: (storeKey: string, job: Job) => void
			getLocalToolCallJobs: (prefix: string) => Record<number, Job>
			isToolCallToBeLoaded: (storeKey: string) => boolean
			addToolCallToLoad: (storeKey: string) => void
		}
		showLogsWithResult?: boolean
		showJobDetailHeader?: boolean
		hideFlowResult?: boolean
		notes?: FlowNote[]
		groups?: FlowValue['groups']
		fillHeight?: boolean
		hideRunTabs?: boolean
		closableDetails?: boolean
	}

	let {
		jobId,
		initialJob = undefined,
		workspaceId = undefined,
		flowJobIds = undefined,
		innerModule = undefined,
		render = true,
		selectedNode = $bindable(undefined),
		selectedJobId = undefined,
		globalModuleStates,
		globalDurationStatuses = [],
		updateRecursiveRefreshFn = undefined,
		isSelectedBranch = true,
		isSubflow = false,
		reducedPolling = false,
		wideResults = false,
		workspace = $operatingWorkspace,
		prefix = undefined,
		topModuleStates = undefined,
		refreshGlobal,
		updateGlobalRefresh,
		subflowParentsGlobalModuleStates = [],
		subflowParentsDurationStatuses = [],
		isForloopSelected = false,
		job = $bindable(undefined),
		rightColumnSelect = $bindable('timeline'),
		localModuleStates = $bindable({}),
		expandedSubflows = $bindable({}),
		localDurationStatuses = $bindable({}),
		customUi,
		onResultStreamUpdate = undefined,
		graphTabOpen,
		isNodeSelected,
		loadExtraLogs = undefined,
		onStart = undefined,
		onJobsLoaded = undefined,
		onDone = undefined,
		toolCallStore,
		showLogsWithResult = false,
		showJobDetailHeader = false,
		hideFlowResult = false,
		notes: notesProp = undefined,
		groups: groupsProp = undefined,
		fillHeight = false,
		hideRunTabs = false,
		closableDetails = false
	}: Props = $props()

	let getTopModuleStates = $derived(topModuleStates ?? localModuleStates)

	// Cache replay check to avoid repeated function calls in the template
	let isReplay = $derived(!!getActiveReplay())

	let resultStreams: Record<string, string | undefined> = $state({})

	if (untrack(() => onResultStreamUpdate) == undefined) {
		onResultStreamUpdate = ({
			jobId,
			result_stream
		}: {
			jobId: string
			result_stream?: string
		}) => {
			resultStreams[jobId] = result_stream
		}
	}

	let recursiveRefresh: Record<string, (clear, root) => Promise<void>> = $state({})
	let updateRecursiveRefreshInner = (
		childJobId: string,
		updateFn: (clear, root) => Promise<void>
	) => {
		if (childJobId) {
			recursiveRefresh[childJobId] = updateFn
		}
	}

	// Add support for the input args assets shown as an asset node
	const _flowGraphAssetsCtx = getContext<FlowGraphAssetContext | undefined>('FlowGraphAssetContext')
	let extendedFlowGraphAssetsCtx = $state(createState(clone(_flowGraphAssetsCtx)))
	setContext('FlowGraphAssetContext', extendedFlowGraphAssetsCtx)
	$effect(() => {
		readFieldsRecursively(_flowGraphAssetsCtx)
		job?.args
		untrack(() => {
			if (extendedFlowGraphAssetsCtx && _flowGraphAssetsCtx) {
				const inputAssets = parseInputArgsAssets(job?.args ?? {})
				const resourceMetadataCache = _flowGraphAssetsCtx.val.resourceMetadataCache
				for (const asset of inputAssets) {
					if (asset.kind === 'resource' && !(asset.path in resourceMetadataCache)) {
						resourceMetadataCache[asset.path] = undefined
						if (!isReplay) {
							ResourceService.getResource({
								workspace: workspace ?? $operatingWorkspace!,
								path: asset.path
							})
								.then((r) => (resourceMetadataCache[asset.path] = r))
								.catch((err) => {})
						}
					}
				}
				extendedFlowGraphAssetsCtx.val = clone(_flowGraphAssetsCtx?.val)
				extendedFlowGraphAssetsCtx.val.additionalAssetsMap['Input'] = inputAssets
			}
		})
	})

	// A linked agent persists no tools on the module, so this read-only viewer resolves them from the
	// resource. Keyed by job rather than flow path: it also renders in the editor's preview pane,
	// where sharing the editor's `${ws}:${flow path}` bucket would let an older run's agent overwrite
	// the tool nodes of the flow being edited.
	let linkedToolsViewScope = $derived(linkedToolsScope(workspace, `job:${job?.id ?? ''}`))
	// Flattened to a string so polling a running flow — which replaces `job` every tick — only
	// re-fetches when the set of linked steps actually changes.
	let linkedAgentRefs = $derived(
		// Flow modules only: resource-imported tool ids are not flow-global, so publishing a nested
		// linked agent under its bare id would supersede a top-level step that happens to share it.
		dfs(job?.raw_flow?.modules ?? [], (m) => m, { skipToolNodes: true })
			.map((m) => {
				const value = m?.value as { type?: string; agent?: string } | undefined
				return value?.type === 'aiagent' && value.agent ? `${m.id}\u0000${value.agent}` : undefined
			})
			.filter((x): x is string => x !== undefined)
			.join('\u0001')
	)
	// Session and fork previews render this viewer against another workspace, passed as `workspaceId`;
	// resolving in the navigation one finds nothing, or an unrelated resource sharing the path. The
	// store scope stays keyed on `workspace` to match what FlowGraphV2 reads — the job id in the key
	// already makes the bucket unique.
	let agentFetchWorkspace = $derived(workspaceId ?? job?.workspace_id ?? $operatingWorkspace)
	// Hold this scope for as long as the viewer is mounted, so the store's cap can't drop tools the
	// run still needs (nothing would refetch them — the set of linked steps hasn't changed).
	$effect(() => {
		const scope = linkedToolsViewScope
		retainLinkedToolsScope(scope)
		return () => releaseLinkedToolsScope(scope)
	})
	$effect(() => {
		const refs = linkedAgentRefs
		const ws = agentFetchWorkspace
		const scope = linkedToolsViewScope
		untrack(() => {
			for (const entry of refs ? refs.split('\u0001') : []) {
				const [moduleId, agentPath] = entry.split('\u0000')
				// Without the draft: this viewer describes a run that has already happened, and it ran
				// the deployed agent.
				publishLinkedAgentTools(agentPath, ws, scope, moduleId, false)
			}
		})
	})

	let jobResults: any[] = $state(
		untrack(() => flowJobIds)?.flowJobs?.map(
			(x, id) => `iter #${id + 1} not loaded by frontend yet`
		) ?? []
	)

	function asWorkflowStatus(x: any): Record<string, WorkflowStatus> {
		if (!x || typeof x !== 'object') return {}
		const result: Record<string, WorkflowStatus> = {}
		for (const [k, v] of Object.entries(x)) {
			if (!k.startsWith('_') || k.startsWith('_step/')) result[k] = v as WorkflowStatus
		}
		return result
	}

	function getStepResults(x: any): Record<string, any> {
		return x?._checkpoint?.completed_steps ?? {}
	}

	let retry_selected = $state('')
	let timeout: number | undefined = undefined

	let selectionManager = new SelectionManager()

	function onGraphSelect(e: string | FlowModule) {
		subflowPathChain = undefined
		if (rightColumnSelect != 'node_definition' && rightColumnSelect != 'tracing') {
			rightColumnSelect = 'node_status'
		}
		if (typeof e == 'string') {
			if (e == 'Input') {
				selectedNode = 'start'
				stepDetail = undefined
			} else if (e == 'Result') {
				selectedNode = 'end'
				stepDetail = 'end'
			} else {
				const id = e.startsWith(AI_TOOL_CALL_PREFIX) ? e.split('-').pop() : e
				const resolved = resolveLoadedExpandedSubflowStep(
					e,
					job?.raw_flow?.modules ?? [],
					expandedSubflows ?? {}
				)
				stepDetail =
					resolved?.module ?? dfs(job?.raw_flow?.modules ?? [], (m) => m).find((m) => m?.id === id)
				subflowPathChain = resolved?.pathChain
				selectedNode = e
				if (e.startsWith(AI_TOOL_CALL_PREFIX)) {
					const [_prefix, agentModuleId, j, _toolModuleId] = e.split('-')
					const parentLoopsPrefix = getParentLoopsPrefix(agentModuleId)
					const jIdx = Number(j)
					const storeKey = parentLoopsPrefix + agentModuleId + '-' + jIdx
					toolCallStore?.addToolCallToLoad(storeKey)
				}
			}
		} else {
			stepDetail = e
			selectedNode = e.id
		}
	}

	/** Selects a step from outside the graph, as a click on its node does. */
	export function selectStep(id: string) {
		selectionManager.selectId(id)
		onGraphSelect(id)
	}

	function onFlowModuleId() {
		let modId = flowJobIds?.moduleId
		if (modId) {
			let prefixedId = buildSubflowKey(modId, prefix)
			updateGlobalRefresh(prefixedId, async (clear, root) => {
				// console.debug('updateGlobalRefreshInner refresh', prefixedId, clear, root)
				await refresh(clear, root) // refresh(true, loopJob)
			})
		}
	}

	function updateModuleStates(
		moduleState: Record<string, GraphModuleState>,
		key: string,
		newValue: GraphModuleState,
		keepType: boolean | undefined
	) {
		if (
			newValue.selectedForloop != undefined &&
			moduleState[key]?.selectedForloop != undefined &&
			newValue.selectedForloop != moduleState[key].selectedForloop
		) {
			let newState = { ...moduleState[key] }
			if (
				newValue.type == 'InProgress' &&
				moduleState[key]?.type != 'InProgress' &&
				!(
					keepType &&
					(moduleState[key]?.type === 'Success' || moduleState[key]?.type === 'Failure')
				)
			) {
				newState.type = 'InProgress'
			} else if (['Success', 'Failure'].includes(newValue.type)) {
				newState.type = newValue.type
			}

			if (
				moduleState[key]?.job_id != newValue.job_id ||
				!deepEqual(moduleState[key]?.args, newValue.args) ||
				!deepEqual(moduleState[key]?.result, newValue.result)
			) {
				newState.args = newValue.args
				newState.result = newValue.result
				newState.job_id = newValue.job_id
			}
			moduleState[key] = newState
			return
		}

		// The attempt picked on the graph lives in the top states only: the step's own viewer does
		// not hold it, so its writes must not drop it. A copy: the same `newValue` is written to the
		// viewer's own states too, and a pick left there would be written back over the next one.
		if (!('selectedAttempt' in newValue) && moduleState[key]?.selectedAttempt != undefined) {
			newValue = { ...newValue, selectedAttempt: moduleState[key].selectedAttempt }
		}

		if (moduleState[key]?.selectedForLoopSetManually) {
			if (
				newValue.selectedForloop != undefined &&
				moduleState[key]?.selectedForloop != newValue.selectedForloop
			) {
				return moduleState
			} else {
				newValue.selectedForLoopSetManually = true
				newValue.selectedForloopIndex = moduleState[key]?.selectedForloopIndex
				newValue.selectedForloop = moduleState[key]?.selectedForloop
			}
		} else if (moduleState[key]?.selectedForloopIndex != undefined) {
			newValue.selectedForloopIndex = moduleState[key]?.selectedForloopIndex
			newValue.selectedForloop = moduleState[key]?.selectedForloop
		}

		if (keepType && (moduleState[key]?.type == 'Success' || moduleState[key]?.type == 'Failure')) {
			newValue.type = moduleState[key].type
		}
		if (!deepEqual(moduleState[key], newValue)) {
			// console.debug('updateModuleStates 2', key, $state.snapshot(moduleState))
			moduleState[key] = newValue
		}
	}

	function buildSubflowKey(key: string, prefix: string | undefined) {
		return prefix ? 'subflow:' + prefix + key : key
	}

	async function refresh(clearLoop: boolean, rootJob: string | undefined) {
		console.debug('refresh', clearLoop, rootJob)
		let modId = flowJobIds?.moduleId
		let topModuleStates = getTopModuleStates

		if (clearLoop) {
			if (!rootJob) {
				if (modId && topModuleStates) {
					let prefixedId = buildSubflowKey(modId, prefix)
					delete topModuleStates[prefixedId] // TODO: this is not working
				}

				if (subflowParentsGlobalModuleStates.length > 0) {
					let subflowModuleStates =
						subflowParentsGlobalModuleStates?.[subflowParentsGlobalModuleStates?.length - 1]

					for (let mod of innerModules ?? []) {
						if (mod.id) {
							delete subflowModuleStates[buildSubflowKey(mod.id, prefix)]
						}
					}
				} else {
					for (let mod of innerModules ?? []) {
						if (mod.id && topModuleStates) {
							let prefixedId = buildSubflowKey(mod.id, prefix)
							delete topModuleStates[prefixedId]
						}
					}
				}
			}
		} else {
			let state = modId ? topModuleStates?.[buildSubflowKey(modId, prefix)] : undefined
			let loopjob = state?.selectedForloop
			let njob = flowJobIds && modId && loopjob ? storedListJobs?.[loopjob] : job

			if (njob) {
				onJobsLoaded?.({ job: njob, force: true })
			}
		}

		let callRec = async (rec: (clear, root) => Promise<void>) => {
			await tick()
			await rec(clearLoop, undefined)
		}
		if (rootJob) {
			let rec = recursiveRefresh[rootJob]
			if (rec) {
				await callRec(rec)
				// console.debug('refresh recursive 1', rec)
			} else {
				// console.debug('refresh recursive no rec', rootJob)
			}
		} else {
			for (let rec of Object.values(recursiveRefresh)) {
				await callRec(rec)
				// console.debug('refresh recursive 2', rec)
			}
		}
	}

	function updateRecursiveRefresh(jobId: string) {
		if (jobId) {
			updateRecursiveRefreshFn?.(jobId, async (clear, root) => {
				// During a clear pass we must descend into children even when this
				// subtree is currently deselected (globalModuleStates empty): clearing
				// the parent loop's selection deselects its iteration viewers before the
				// recursion reaches them, and their stale branch-step states would leak
				// into the newly selected iteration otherwise.
				if (clear || globalModuleStates.length > 0 || isSubflow) {
					await refresh(clear, root)
				}
			})
		}
	}

	function setModuleState(
		key: string,
		value: Partial<GraphModuleState>,
		force?: boolean,
		keepType?: boolean
	) {
		let newValue = { ...(localModuleStates[key] ?? {}), ...value }
		if (!deepEqual(localModuleStates[key], value) || force) {
			// console.debug('setModuleState', key, force, keepType, $state.snapshot(value))
			;[localModuleStates, ...globalModuleStates].forEach((s) => {
				updateModuleStates(s, key, newValue, keepType)
			})
			if (prefix) {
				let prefixedId = buildSubflowKey(key, prefix)
				subflowParentsGlobalModuleStates.forEach((s) => {
					updateModuleStates(s, prefixedId, newValue, keepType)
				})
			}
		}
	}

	function setDurationStatusByJob(
		key: string,
		id: string,
		value: DurationStatus['byJob'][string],
		overwrite: boolean = false
	) {
		if (!deepEqual(localDurationStatuses[key]?.byJob?.[id], value)) {
			if (localDurationStatuses[key]?.byJob == undefined) {
				localDurationStatuses[key] = { byJob: {} }
			}
			localDurationStatuses[key].byJob = {
				[id]: value,
				...(overwrite ? {} : (localDurationStatuses[key].byJob ?? {}))
			}

			globalDurationStatuses.forEach((s) => {
				s[key].byJob = { [id]: value, ...(overwrite ? {} : (s[key].byJob ?? {})) }
			})
			if (prefix) {
				subflowParentsDurationStatuses.forEach((s) => {
					s[buildSubflowKey(key, prefix)].byJob = {
						[id]: value,
						...(overwrite ? {} : (s[buildSubflowKey(key, prefix)].byJob ?? {}))
					}
				})
			}
		}
	}

	function initializeByJob(modId: string) {
		if (localDurationStatuses[modId] == undefined) {
			localDurationStatuses[modId] = { byJob: {} }
		}
		globalDurationStatuses.forEach((x) => {
			if (x[modId] == undefined) {
				x[modId] = { byJob: {} }
			}
		})
		if (prefix) {
			subflowParentsDurationStatuses.forEach((x) => {
				let key = buildSubflowKey(modId, prefix)
				if (x[key] == undefined) {
					x[key] = { byJob: {} }
				}
			})
		}
	}

	let innerModules = $state(undefined) as FlowStatusModule[] | undefined
	function updateStatus(status: FlowStatus) {
		innerModules =
			status?.modules?.concat(
				status.failure_module.type != 'WaitingForPriorSteps' ? status.failure_module : []
			) ?? []
		if (status.preprocessor_module) {
			innerModules.unshift(status.preprocessor_module)
		}
		updateInnerModules(status)

		let jobStatus = job?.flow_status?.modules?.[job?.flow_status.step]

		if (jobStatus && jobStatus.count != undefined) {
			suspendStatus.val[jobId ?? ''] = { nb: jobStatus.count, job: job!, prefix }
		} else if (suspendStatus.val[jobId ?? ''] != undefined) {
			delete suspendStatus.val[jobId ?? '']
		}
	}

	function updateDurationStatuses(
		key: string,
		durationStatuses: Record<string, DurationStatus['byJob'][string]>
	) {
		if (localDurationStatuses[key] == undefined) {
			localDurationStatuses[key] = { byJob: {} }
		}
		localDurationStatuses[key].byJob = durationStatuses
		globalDurationStatuses.forEach((s) => {
			if (s[key] == undefined) {
				s[key] = { byJob: {} }
			}
			s[key].byJob = durationStatuses
		})
		if (prefix) {
			subflowParentsDurationStatuses.forEach((s) => {
				if (s[key] == undefined) {
					s[key] = { byJob: {} }
				}
				s[key].byJob = durationStatuses
			})
		}
	}

	let jobMissingStartedAt: Record<string, number | 'P'> = {}

	let setSelectedLoopSwitch = useThrottle(async (lastStarted: string, mod: FlowStatusModule) => {
		let position = mod.flow_jobs?.indexOf(lastStarted)
		if (!position) return
		for (const flow_job of mod.flow_jobs ?? []) {
			if (flow_job === lastStarted) {
				break
			} else if (flow_job !== lastStarted && suspendStatus.val[flow_job]) {
				delete suspendStatus.val[flow_job]
			}
		}
		setIteration(position, lastStarted, false, mod.id ?? '', true)
	}, 2000)

	const NIL_JOB = '00000000-0000-0000-0000-000000000000'

	// An approval's wait, and its denial or timeout, are recorded on the step after the one that
	// asks for it (a virtual `<id>-v` step when it is the last), which fails without a job. The run
	// ended at the approval, so that is the step to mark. The error name is gone when an error
	// handler ran; a script or subflow step cannot otherwise fail without a job, unlike a branch or
	// loop whose predicate or iterator threw.
	let deniedApprovalId: string | undefined = $state(undefined)
	// The step the denial is recorded on, which the error handler's state names as the one
	// that failed. The handler itself is only given the denial error, with no step.
	let deniedStepId: string | undefined = undefined
	function findDeniedApproval(
		status: FlowStatus
	): { approval: string | undefined; step: string | undefined } | undefined {
		const raw = job?.raw_flow?.modules
		const i = status.modules.findIndex((m) => m.type === 'Failure' && m.job === NIL_JOB)
		if (i < 1 || status.modules[i - 1].type !== 'Success' || !raw?.[i - 1]?.suspend) {
			return undefined
		}
		const errorName = job?.['result']?.error?.name
		const nextType = raw[i]?.value.type
		return ['SuspendedDisapproved', 'SuspendedTimedOut'].includes(errorName) ||
			!['branchone', 'branchall', 'trycatch', 'forloopflow', 'whileloopflow'].includes(
				nextType ?? ''
			)
			? { approval: status.modules[i - 1].id, step: status.modules[i].id }
			: undefined
	}

	/** The step an error handler's marker hangs from: the approval, when the run ended there. */
	function failedStepOf(mod: FlowStatusModule): string | undefined {
		const parent = mod['parent_module']
		return parent != undefined && parent === deniedStepId ? deniedApprovalId : parent
	}

	/** The step waiting for or running its next attempt, if any. */
	let retryingStepId: string | undefined = undefined

	// A concurrency limit moves a waiting step's due time each time it holds it back, often by
	// only a few seconds, so a step still waiting once that time has passed is read again, at
	// most every 5s. The parent flow does not change meanwhile, hence the timer below.
	const waitingStepChecks = new Map<string, number>()
	// A step's concurrency key is written as it is queued: one without can never be held, so
	// past the end of its sleep only a change of the parent flow can change what it waits for.
	const unlimitedSteps = new Set<string>()
	function waitingStepDue(mod: FlowStatusModule): boolean {
		const last = waitingStepChecks.get(mod.job ?? '')
		if (last != undefined && Date.now() - last < 5000) return false
		const scheduledFor = localModuleStates[mod.id ?? '']?.scheduled_for
		return scheduledFor == undefined || new Date(scheduledFor) <= getDbClockNow()
	}

	function loadWaitingStep(mod: FlowStatusModule, retrying: boolean) {
		waitingStepChecks.set(mod.job ?? '', Date.now())
		const workspace = workspaceId ?? $operatingWorkspace ?? ''
		Promise.all([
			JobService.getJob({ workspace, id: mod.job ?? '', noLogs: true, noCode: true }),
			ConcurrencyGroupsService.getConcurrencyKeyStatus({ id: mod.job ?? '' }).catch(() => undefined)
		])
			.then(([job, held]) => {
				// The step may have started or ended while this was in flight.
				const now = innerModules?.find((m) => m.id === mod.id)
				if (now?.type !== 'WaitingForExecutor' || now.job !== mod.job) return
				if (held === null) unlimitedSteps.add(mod.job ?? '')
				const scheduledFor: string | undefined = job?.['scheduled_for']
				// Once let in, a held job only waits for a worker.
				const waiting_reason: GraphModuleState['waiting_reason'] =
					held?.deferred_from && !held.released_at
						? 'concurrency'
						: scheduledFor &&
							  new Date(scheduledFor) > getDbClockNow() &&
							  !retrying &&
							  sleepsBefore(mod.id)
							? 'sleep'
							: undefined
				setModuleState(mod.id ?? '', {
					type: mod.type,
					scheduled_for: job?.['scheduled_for'],
					waiting_reason,
					concurrency_key: waiting_reason === 'concurrency' ? held?.key : undefined,
					held_since:
						waiting_reason === 'concurrency' ? (held?.deferred_from ?? undefined) : undefined,
					job_id: job?.id,
					parent_module: failedStepOf(mod),
					args: job?.args,
					tag: job?.tag,
					script_hash: job?.script_hash
				})
				// So the timeline draws the wait while it lasts.
				if (waiting_reason && job?.created_at)
					setDurationStatusByJob(
						mod.id ?? '',
						job.id,
						{ created_at: new Date(job.created_at).getTime() },
						true
					)
			})
			.catch((e) => {
				console.error(`Could not load inner module for job ${mod.job}`, e)
			})
	}

	$effect(() => {
		if (job?.type !== 'QueuedJob' || isReplay) return
		const id = setInterval(() => {
			innerModules?.forEach((mod) => {
				if (
					mod.type === 'WaitingForExecutor' &&
					(!unlimitedSteps.has(mod.job ?? '') ||
						localModuleStates[mod.id ?? '']?.waiting_reason === 'sleep') &&
					waitingStepDue(mod)
				) {
					loadWaitingStep(mod, mod.id === retryingStepId)
				}
			})
		}, 5000)
		return () => clearInterval(id)
	})

	/** Whether the step before `id` sleeps once done, which pushes `id` back by that long. */
	function sleepsBefore(id: string | undefined): boolean {
		const raw = job?.raw_flow?.modules ?? []
		const i = raw.findIndex((m) => m.id === id)
		return i > 0 && !!raw[i - 1].sleep
	}
	function updateInnerModules(status: FlowStatus) {
		const found = findDeniedApproval(status)
		const denied = found?.approval
		deniedApprovalId = denied
		deniedStepId = found?.step
		if (denied != undefined && localModuleStates[denied]?.type !== 'Failure') {
			setModuleState(denied, { type: 'Failure' })
		}
		// While a step waits for its next attempt, its module status is replaced and its failed
		// attempts are only in the flow's `retry`. That belongs to the current step unless its
		// attempts are already another step's: `retry` is only cleared when a step succeeds, so
		// a step that failed with continue_on_error leaves its own behind for the next one.
		const failedJobs = status.retry?.failed_jobs ?? []
		const retryingId =
			failedJobs.length && !status.modules.some((m) => m.failed_retries?.includes(failedJobs[0]))
				? status.modules[status.step]?.id
				: undefined
		retryingStepId = retryingId
		const claimedAttempts = new Set<string>()
		if (localModuleStates) {
			innerModules?.forEach((mod, i) => {
				// The step's job may have loaded before this flow recorded the step as failed.
				if (mod.type === 'Failure' && localModuleStates[mod.id ?? '']?.type === 'Success') {
					setModuleState(mod.id ?? '', { type: 'Failure' })
				}
				// The step after an approval step is the one that waits for it.
				const approvalStep = innerModules?.[i - 1]
				const approvalWait =
					mod.id &&
					job?.id &&
					approvalStep?.id &&
					approvalStep.type === 'Success' &&
					mod.type === 'WaitingForEvents'
						? {
								job: job.id,
								workspace: job.workspace_id,
								step: approvalStep.id,
								required: mod.count ?? 1
							}
						: undefined
				if (mod.id && !deepEqual(approvalWait, localModuleStates[mod.id]?.approval_wait)) {
					setModuleState(mod.id, { approval_wait: approvalWait })
				}
				if (mod.type === 'WaitingForEvents' && innerModules?.[i - 1]?.type === 'Success') {
					setModuleState(mod.id ?? '', {
						type: mod.type,
						args: job?.args,
						tag: job?.tag,
						script_hash: job?.script_hash
					})
				} else if (mod.type === 'WaitingForExecutor' && waitingStepDue(mod)) {
					if (!isReplay) {
						loadWaitingStep(mod, mod.id === retryingId)
					}
				} else if (
					(mod.flow_jobs || mod.branch_chosen) &&
					(mod.type == 'Success' || mod.type == 'Failure') &&
					!['Success', 'Failure'].includes(localModuleStates?.[mod.id ?? '']?.type)
				) {
					let branchChosen = mod.branch_chosen
						? {
								branchChosen:
									mod.branch_chosen.type == 'default' ? 0 : (mod.branch_chosen.branch ?? 0) + 1
							}
						: {}
					// console.debug('updateInnerModules', mod.id, mod.type, branchChosen)
					setModuleState(
						mod.id ?? '',
						{
							type: mod.type,
							...branchChosen
						},
						true
					)
				} else if (isForloopSelected) {
					setModuleState(mod.id ?? '', {}, true)
				}

				// Once `catch` starts, `job` is its run; a retry of the step then starts over from `try`.
				if (mod.caught_job !== localModuleStates[mod.id ?? '']?.caught_job) {
					setModuleState(mod.id ?? '', {
						caught_job: mod.caught_job,
						branchChosen: mod.caught_job ? 1 : 0
					})
				}

				if (mod.flow_jobs_success || mod.flow_jobs_duration || mod.flow_jobs) {
					setModuleState(mod.id ?? '', {
						flow_jobs_success: mod.flow_jobs_success,
						flow_jobs_labels: mod.flow_jobs_labels,
						flow_jobs_duration: mod.flow_jobs_duration,
						flow_jobs: mod.flow_jobs,
						iteration_total: mod.iterator?.itered_len ?? mod.flow_jobs?.length
					})
				}

				// A preprocessor retry is written at step -1, which jsonb_set reads as the last
				// step: ignore it there until that step starts.
				// The step after one that failed with continue_on_error is stored with that step's
				// attempts too, so an attempt belongs to the first step that lists it.
				const ownAttempts =
					mod.type !== 'WaitingForPriorSteps'
						? mod.failed_retries?.filter((id) => !claimedAttempts.has(id))
						: undefined
				ownAttempts?.forEach((id) => claimedAttempts.add(id))
				const attempts = ownAttempts?.length
					? ownAttempts
					: mod.id != undefined && mod.id === retryingId
						? failedJobs
						: undefined
				// The step's own job is its last attempt, unless it is still one of the failed ones
				// while the next waits to be scheduled.
				const lastJob =
					attempts?.length && mod.job && mod.job !== NIL_JOB && !attempts.includes(mod.job)
						? mod.job
						: undefined
				const attemptJobs = attempts?.length
					? [...attempts, ...(lastJob ? [lastJob] : [])]
					: undefined
				const attemptJobsSuccess = attemptJobs?.map((id) =>
					id === lastJob
						? mod.type === 'Success'
							? true
							: mod.type === 'Failure'
								? false
								: undefined
						: false
				)
				const current = localModuleStates[mod.id ?? '']
				if (
					!deepEqual(attempts, current?.failed_retries) ||
					!deepEqual(attemptJobs, current?.attempt_jobs) ||
					!deepEqual(attemptJobsSuccess, current?.attempt_jobs_success)
				) {
					setModuleState(mod.id ?? '', {
						retries: attempts?.length,
						failed_retries: attempts,
						attempt_jobs: attemptJobs,
						attempt_jobs_success: attemptJobsSuccess
					})
				}

				if (mod.flow_jobs_duration && mod.flow_jobs) {
					let key = buildSubflowKey(mod.id ?? '', prefix)
					let durationStatuses = Object.fromEntries(
						mod.flow_jobs.map((flowJobId, idx) => {
							let started_at_str = mod.flow_jobs_duration?.started_at?.[idx]
							let started_at = started_at_str ? new Date(started_at_str).getTime() : undefined
							let duration_ms = mod.flow_jobs_duration?.duration_ms?.[idx]
							if (started_at == undefined) {
								let missingStartedAt = jobMissingStartedAt[flowJobId]
								if (missingStartedAt != 'P') {
									started_at = missingStartedAt
								}
							} else {
								delete jobMissingStartedAt[flowJobId]
							}
							return [
								flowJobId,
								{
									created_at: started_at,
									started_at: started_at,
									duration_ms: duration_ms
								}
							]
						})
					)
					let missingStartedAtIds = Object.keys(durationStatuses)
						.filter(
							(id) => durationStatuses[id].created_at == undefined && jobMissingStartedAt[id] != 'P'
						)
						.slice(0, 100)

					updateDurationStatuses(key, durationStatuses)

					if (missingStartedAtIds.length > 0) {
						// Mark as pending to prevent duplicate fetches
						missingStartedAtIds.forEach((id) => {
							jobMissingStartedAt[id] = 'P'
						})
						if (!isReplay) {
							JobService.getStartedAtByIds({
								workspace: workspaceId ?? $operatingWorkspace ?? '',
								requestBody: missingStartedAtIds
							})
								.then((jobs) => {
									let lastStarted: string | undefined = undefined
									let anySet = false
									let nDurationStatuses = localDurationStatuses[key]?.byJob
									missingStartedAtIds.forEach((id, idx) => {
										const startedAt = jobs[idx]
										const time = startedAt ? new Date(startedAt).getTime() : undefined
										if (time) {
											jobMissingStartedAt[id] = time
										} else {
											delete jobMissingStartedAt[id]
										}
										if (nDurationStatuses && time) {
											if (!nDurationStatuses[id]?.duration_ms) {
												anySet = true
												lastStarted = id
												nDurationStatuses[id] = {
													created_at: time,
													started_at: time
												}
											}
										}
									})
									if (anySet) {
										updateDurationStatuses(key, nDurationStatuses)
										if (lastStarted) setSelectedLoopSwitch(lastStarted, mod)
									}
								})
								.catch((e) => {
									console.error(`Could not load inner module duration status for job ${mod.job}`, e)
								})
						}
					} else {
						setIteration(0, mod.flow_jobs?.[0] ?? '', false, mod.id ?? '', true)
					}
				}

				if (mod.agent_actions && mod.id) {
					setModuleState(mod.id, {
						agent_actions: mod.agent_actions,
						agent_actions_success: mod.agent_actions_success
					})
					mod.agent_actions.forEach((action, idx) => {
						if (!mod.id) {
							return
						}
						const stateId = getAgentActionStateId(idx, mod.id, action)
						const success = mod.agent_actions_success?.[idx]
						if (action.type == 'tool_call') {
							setModuleState(stateId, {
								job_id: action.job_id,
								type: success != undefined ? (success ? 'Success' : 'Failure') : 'InProgress'
							})
						} else if (action.type == 'approval' || action.type == 'question') {
							setModuleState(stateId, {
								type: success != undefined ? (success ? 'Success' : 'Failure') : 'WaitingForEvents'
							})
						} else if (action.type == 'mcp_tool_call') {
							setModuleState(stateId, {
								type: success != undefined ? (success ? 'Success' : 'Failure') : 'InProgress'
							})
						} else {
							setModuleState(stateId, {
								type: 'Success'
							})
						}
					})
				}
			})
		}
	}

	let debounceJobId: string | undefined = undefined
	let lastRefreshed: Date | undefined = undefined
	function debounceLoadJobInProgress() {
		const pollingRate = reducedPolling ? 5000 : 1000
		if (
			lastRefreshed &&
			new Date().getTime() - lastRefreshed.getTime() < pollingRate &&
			debounceJobId == jobId
		) {
			timeout && clearTimeout(timeout)
		}
		timeout = setTimeout(() => {
			loadJobInProgress()
			lastRefreshed = new Date()
			debounceJobId = jobId
			timeout = undefined
		}, pollingRate)
	}

	let notAnonynmous = $state(false)
	let started = false
	let jobLoader: JobLoader | undefined = undefined

	function setJob(newJob: Job, force: boolean) {
		if (!deepEqual(job, newJob) || isForloopSelected || force || innerModules == undefined) {
			if (initialJob) {
				// keep raw_flow/raw_code from initial job if they exist
				job = {
					...newJob,
					raw_flow: initialJob.raw_flow ?? newJob.raw_flow,
					raw_code: initialJob.raw_code ?? newJob.raw_code
				}
			} else {
				job = newJob
			}
			job?.flow_status && updateStatus(job?.flow_status)
			onJobsLoaded?.({ job, force: false })
			notAnonynmous = false
			if (job?.type == 'CompletedJob' && !destroyed) {
				onDone?.({ job })
			}
		}
	}
	async function loadJobInProgress() {
		if (!started) {
			started = true
			onStart?.()
		}
		if (jobId != '00000000-0000-0000-0000-000000000000') {
			try {
				if (
					jobId == initialJob?.id &&
					initialJob?.id != undefined &&
					initialJob?.type === 'CompletedJob'
				) {
					setJob(initialJob, false)
				} else {
					jobLoader?.watchJob(jobId, {
						change(newJob) {
							setJob(newJob, true)
						},
						resultStreamUpdate({ id, result_stream }: { id: string; result_stream?: string }) {
							onResultStreamUpdate?.({ jobId: id, result_stream })
						},
						loadExtraLogs({ id, logs }: { id: string; logs: string }) {
							if (id == jobId && job) {
								job.logs = logs
							}
							if (loadExtraLogs) {
								loadExtraLogs(logs)
							}
						}
					})
				}
			} catch (e) {
				if (
					e?.body?.includes('As a non logged in user, you can only see jobs ran by anonymous users')
				) {
					notAnonynmous = true
				} else {
					console.error(e)
				}
			}
		}
	}

	let destroyed = false

	updateRecursiveRefresh(untrack(() => jobId))

	async function updateJobId() {
		if (jobId !== job?.id || innerModules == undefined) {
			localModuleStates = {}
			flowTimeline?.reset()
			timeout && clearTimeout(timeout)
			innerModules = undefined
			if (flowJobIds) {
				let modId = flowJobIds?.moduleId ?? ''

				if (localDurationStatuses[modId] == undefined) {
					localDurationStatuses[modId] = { byJob: {} }
				}
				let prefixed = buildSubflowKey(modId, prefix)
				globalDurationStatuses.forEach((x) => {
					if (x[prefixed] == undefined) {
						x[prefixed] = { byJob: {} }
					}
				})
			} else {
				recursiveRefresh = {}
				localDurationStatuses = {}
				updateRecursiveRefresh(jobId)
			}
			await loadJobInProgress()
		}
	}

	let forloop_selected = $derived(
		getTopModuleStates?.[buildSubflowKey(flowJobIds?.moduleId ?? '', prefix)]?.selectedForloop
	)

	onDestroy(() => {
		destroyed = true
		timeout && clearTimeout(timeout)
		// sub?.()
	})

	function getAgentActionContent(agentResult: any, actionIndex: number): unknown | undefined {
		if (!agentResult?.messages || !Array.isArray(agentResult.messages)) return undefined
		// A background tool's result arrives later as a user message tagged with the action its
		// job started: it is not an action of its own, and it answers that one.
		const isBackgroundResult = (m: any) => m.role === 'user' && m.agent_action?.type === 'tool_call'
		const tagged = agentResult.messages.filter((m: any) => m.agent_action)
		const message = tagged.filter((m: any) => !isBackgroundResult(m))[actionIndex]
		const jobId = message?.agent_action?.job_id
		const result = jobId
			? tagged.find((m: any) => isBackgroundResult(m) && m.agent_action.job_id === jobId)
			: undefined
		return (result ?? message)?.content
	}

	function isSuccess(arg: any): boolean | undefined {
		if (arg == undefined) {
			return undefined
		} else {
			return arg == true
		}
	}

	function pickedAttempt(mod: FlowStatusModule): string | undefined {
		return getTopModuleStates?.[buildSubflowKey(mod.id ?? '', prefix)]?.selectedAttempt
	}

	// A running parallel module keeps this flow's own id in `job` (its children are only in
	// `flow_jobs`), so passing it through would make the nested viewer watch this flow again.
	function innerViewerJobId(mod: FlowStatusModule): string {
		if (mod.job && mod.job == job?.id && mod.flow_jobs?.length) {
			return mod.flow_jobs[0]
		}
		return mod.job ?? ''
	}

	function onJobsLoadedInner(mod: FlowStatusModule, job: Job, force?: boolean): void {
		let id = mod.id
		if (id && ((mod.flow_jobs ?? []).length == 0 || force)) {
			// console.debug('onJobsLoadedInner', id, job.id, force)
			if (flowStateStore) {
				flowStateStore[buildSubflowKey(id, prefix)] = {
					...(flowStateStore?.[buildSubflowKey(id, prefix)] ?? {}),
					previewResult: job['result'],
					previewArgs: job.args,
					previewJobId: job.id,
					previewSuccess: job['success'],
					previewLogs: job['logs']
				}
			}

			initializeByJob(id)
			let started_at = job.started_at ? new Date(job.started_at).getTime() : undefined
			if (job.type == 'QueuedJob') {
				setModuleState(
					id,
					{
						type: 'InProgress',
						job_id: job.id,
						logs: job.logs,
						args: job.args,
						tag: job.tag,
						started_at,
						parent_module: failedStepOf(mod),
						script_hash: job.script_hash,
						workflow_as_code_status: job['workflow_as_code_status']
					},
					force
				)
				setDurationStatusByJob(
					id,
					job.id,
					{
						created_at: job.created_at ? new Date(job.created_at).getTime() : undefined,
						started_at
					},
					true
				)
			} else {
				const parent_module = failedStepOf(mod)

				// Delete existing failure node attached to the same parent module
				removeFailureNode(id, parent_module)

				setModuleState(
					id,
					{
						args: job.args,
						// A subflow whose error handler recovered is a success on its own but a
						// failed step to this flow, which reacts to it as to any failure.
						type:
							job['success'] && mod.type !== 'Failure' && id !== deniedApprovalId
								? 'Success'
								: 'Failure',
						logs: job.logs,
						result: job['result'],
						job_id: job.id,
						job_kind: job.job_kind,
						tag: job.tag,
						parent_module,
						duration_ms: job['duration_ms'],
						started_at: started_at,
						flow_jobs: mod.flow_jobs,
						flow_jobs_success: mod.flow_jobs_success,
						flow_jobs_labels: mod.flow_jobs_labels,
						flow_jobs_duration: mod.flow_jobs_duration,
						iteration_total: mod.iterator?.itered_len,
						skipped: mod.skipped,
						agent_actions: mod.agent_actions,
						script_hash: job.script_hash,
						workflow_as_code_status: job['workflow_as_code_status']
					},
					force
				)

				setDurationStatusByJob(
					id,
					job.id,
					{
						created_at: job.created_at ? new Date(job.created_at).getTime() : undefined,
						started_at,
						duration_ms: job['duration_ms']
					},
					true
				)
			}
		}
	}

	async function setIteration(
		j: number,
		id: string,
		clicked: boolean,
		modId: string,
		isForloop: boolean
	) {
		if (modId) {
			let prefixedId = buildSubflowKey(modId, prefix)

			let topModuleStates = getTopModuleStates
			let state = topModuleStates?.[prefixedId]

			if (clicked && state?.selectedForloop) {
				await refreshGlobal?.(prefixedId, true, state.selectedForloop)
			}
			let manualOnce = state?.selectedForLoopSetManually
			if (
				clicked ||
				(!manualOnce &&
					(state == undefined || !isForloop || j >= (state.selectedForloopIndex ?? -1)))
			) {
				let setManually = clicked || manualOnce

				let newState: Partial<GraphModuleState> = {
					...(state ?? {}),
					selectedForloop: id,
					selectedForloopIndex: j,
					selectedForLoopSetManually: setManually
				}

				const selectedNotEqual =
					id != state?.selectedForloop ||
					j != state?.selectedForloopIndex ||
					setManually != state?.selectedForLoopSetManually
				// console.debug('setIteration', selectedNotEqual, state, topModuleStates)
				if (selectedNotEqual) {
					if (topModuleStates) {
						topModuleStates[prefixedId] = {
							type: 'WaitingForPriorSteps',
							args: {},
							...newState
						}
					}
				}
			}

			if (clicked) {
				await refreshGlobal?.(prefixedId, false, id)
			}
		}
	}

	function innerJobLoaded(jobLoaded: Job, j: number, clicked: boolean, force: boolean) {
		let modId = flowJobIds?.moduleId

		if (modId) {
			setIteration(
				j,
				jobLoaded.id,
				clicked,
				modId,
				innerModule?.type == 'forloopflow' || innerModule?.type == 'whileloopflow'
			)

			let prefixedId = buildSubflowKey(modId, prefix)

			// if (flowStateStore) {
			// 	flowStateStore[modId] = {
			// 		...((flowStateStore[modId] as object) ?? {}),
			// 		previewResult: jobLoaded.args
			// 	}
			// }
			if (flowStateStore && flowStateStore[prefixedId] == undefined) {
				flowStateStore[prefixedId] = {}
			}
			if (flowStateStore) {
				if (
					!flowStateStore?.[prefixedId]?.previewResult ||
					!Array.isArray(flowStateStore[prefixedId]?.previewResult)
				) {
					flowStateStore[prefixedId].previewResult = []
				}
				flowStateStore[prefixedId].previewArgs = jobLoaded.args
			}
			if (jobLoaded.type == 'QueuedJob') {
				jobResults[j] = 'Job in progress ...'
			} else if (jobLoaded.type == 'CompletedJob') {
				if (flowStateStore?.[prefixedId]) {
					flowStateStore[prefixedId].previewResult[j] = jobLoaded.result
				}
				jobResults[j] = jobLoaded.result
			}

			let started_at = jobLoaded.started_at ? new Date(jobLoaded.started_at).getTime() : undefined

			let created_at = jobLoaded.created_at ? new Date(jobLoaded.created_at).getTime() : undefined

			let job_id = jobLoaded.id
			initializeByJob(modId)

			let v: Partial<GraphModuleState> = {
				started_at,
				flow_jobs: flowJobIds?.flowJobs,
				flow_jobs_success: flowJobIds?.flowJobsSuccess,
				flow_jobs_labels: flowJobIds?.flowJobsLabels,
				flow_jobs_duration: flowJobIds?.flowJobsDuration,
				iteration_total: flowJobIds?.length,
				duration_ms: undefined
			}

			let currentIndex = getTopModuleStates?.[prefixedId]?.selectedForloopIndex == j

			if (currentIndex) {
				v.logs = jobLoaded.logs
				v.args = jobLoaded.args
				v.job_id = jobLoaded.id
			}
			if (jobLoaded.type == 'QueuedJob') {
				if (started_at && localModuleStates[modId]?.type != 'InProgress') {
					v.type = 'InProgress'
				}
			} else if (jobLoaded.type == 'CompletedJob') {
				v.flow_jobs_results = jobResults
				if (currentIndex) {
					v.result = jobLoaded.result
				}
			}
			setModuleState(modId, v, force, true)
			if (innerModule?.type == 'branchall') {
				if (jobLoaded.type == 'QueuedJob') {
					setDurationStatusByJob(
						modId,
						job_id,
						{
							created_at,
							started_at
						},
						false
					)
				} else if (jobLoaded.type == 'CompletedJob') {
					setDurationStatusByJob(
						modId,
						job_id,
						{
							created_at,
							started_at,
							duration_ms: jobLoaded.duration_ms
						},
						false
					)
				}
			}

			if (jobLoaded.job_kind == 'script' || isScriptPreview(jobLoaded.job_kind)) {
				let id: string | undefined = undefined
				if (
					(innerModule?.type == 'forloopflow' || innerModule?.type == 'whileloopflow') &&
					innerModule.modules.length == 1
				) {
					id = innerModule?.modules?.[0]?.id
				}
				if (id) {
					onJobsLoadedInner({ id } as FlowStatusModule, jobLoaded)
				}
			}
		}
	}

	let flowTimeline: FlowTimeline | undefined = $state()

	let stepDetail: FlowModule | string | undefined = $state(undefined)
	let subflowPathChain: string[] | undefined = $state(undefined)

	let storedListJobs: Record<number, Job> = $state({})

	let selectedToolCall: string | undefined = $state(undefined)

	let wrapperHeight: number = $state(0)

	function removeFailureNode(id: string, parent_module: any) {
		if (id?.startsWith('failure-') && parent_module) {
			;[...globalModuleStates, localModuleStates].forEach((stateMap) => {
				if (id) {
					Object.keys(stateMap).forEach((key) => {
						if (stateMap[key]?.parent_module == parent_module) {
							delete stateMap[key]
						}
					})
				}
			})
		}
	}

	export type FlowModuleForTimeline = {
		id: string
		type: FlowModuleValue['type']
		suspend?: boolean
		/** Shown in place of the id. */
		label?: string
		/** The fixed sleep of the step before it, in seconds. */
		sleepBefore?: number
		/** An inline script with a concurrency limit, which can be held back. */
		limited?: boolean
	}

	// Sleeps in branches and loop bodies are not looked at.
	function timelineExtras(
		modules: FlowModule[]
	): Map<string, { sleepBefore?: number; limited?: boolean }> {
		const extras = new Map<string, { sleepBefore?: number; limited?: boolean }>()
		modules.forEach((m, i) => {
			const sleep = modules[i - 1]?.sleep
			const v = m.value
			extras.set(m.id, {
				sleepBefore: sleep?.type === 'static' ? Number(sleep.value) || undefined : undefined,
				limited: v.type === 'rawscript' && (v.concurrent_limit ?? 0) > 0
			})
		})
		return extras
	}

	function allModulesForTimeline(
		modules: FlowModule[],
		expandedSubflows: Record<string, { modules: FlowModule[]; groups?: any[] }>
	): FlowModuleForTimeline[] {
		const topExtras = timelineExtras(modules)
		const ids = dfs(
			modules,
			(x) =>
				({
					id: x.id,
					type: x.value.type,
					suspend: x.suspend != undefined,
					label: x.id === AGENT_STEP_ID ? agentStepLabel(job?.script_path) : undefined,
					...topExtras.get(x.id)
				}) as FlowModuleForTimeline,
			{
				skipToolNodes: true
			}
		)

		function rec(
			ids: FlowModuleForTimeline[],
			prefix: string | undefined
		): FlowModuleForTimeline[] {
			return ids.concat(
				ids.flatMap(({ id }) => {
					let fms = expandedSubflows[id]?.modules
					let oid = id.split(':').pop()
					if (!oid) {
						return []
					}
					let nprefix = buildPrefix(prefix, oid)
					const extras = fms ? timelineExtras(fms) : undefined
					return fms
						? rec(
								dfs(
									fms,
									(x) => ({
										id: x.id.startsWith('subflow:') ? x.id : buildSubflowKey(x.id, nprefix),
										type: x.value.type,
										suspend: x.suspend != undefined,
										...extras?.get(x.id)
									}),
									{ skipToolNodes: true }
								),
								nprefix
							)
						: []
				})
			)
		}

		return rec(ids, undefined)
	}

	let subflowsSize = $state(500)

	// Splitpanes sizes for graph and details sections
	let graphPaneSize = $state(66)
	let detailsPaneSize = $state(34)

	let detailsDismissed = $state(false)
	let detailsOpen = $derived(!closableDetails || !!selectedNode || !detailsDismissed)

	// Splitpanes keeps a lone pane at its bound size rather than growing it to fill the row.
	$effect.pre(() => {
		if (!closableDetails) return
		graphPaneSize = detailsOpen ? 54 : 100
		detailsPaneSize = 46
	})

	function setParentModuleState(modId: string, state: Partial<GraphModuleState>) {
		;[localModuleStates, ...globalModuleStates].forEach((stateMap) => {
			if (stateMap[modId]) {
				stateMap[modId] = { ...stateMap[modId], ...state }
			}
		})
		if (prefix) {
			let prefixedId = buildSubflowKey(modId, prefix)
			subflowParentsGlobalModuleStates.forEach((stateMap) => {
				if (stateMap[prefixedId]) {
					stateMap[prefixedId] = { ...stateMap[prefixedId], ...state }
				}
			})
		}
	}
	async function onSelectedIteration(
		detail:
			| { id: string; index: number; manuallySet: true; moduleId: string }
			| { manuallySet: false; moduleId: string }
	) {
		let prefixedId = buildSubflowKey(detail.moduleId, prefix)
		const attemptJobs = getTopModuleStates?.[prefixedId]?.attempt_jobs
		if (detail.manuallySet && attemptJobs?.includes(detail.id)) {
			// As for a loop iteration, the step's own viewer is pointed at the picked attempt. A
			// subflow step's states for its own steps (`subflow:<step>:…`) are dropped first: the
			// picked attempt may not run them all, and nothing else would clear them.
			const shown = getTopModuleStates?.[prefixedId]?.job_id
			if (shown && shown !== detail.id) {
				const innerPrefix =
					(prefixedId.startsWith('subflow:') ? prefixedId : 'subflow:' + prefixedId) + ':'
				for (const states of [localModuleStates, ...globalModuleStates]) {
					for (const key of Object.keys(states)) {
						if (key.startsWith(innerPrefix)) delete states[key]
					}
				}
			}
			setParentModuleState(detail.moduleId, {
				selectedAttempt: detail.id === attemptJobs[attemptJobs.length - 1] ? undefined : detail.id
			})
			return
		}
		if (detail.manuallySet) {
			let rootJobId = detail.id
			await tick()

			let previousId = getTopModuleStates?.[prefixedId]?.selectedForloop
			if (previousId) {
				await refreshGlobal?.(prefixedId, true, previousId)
			}

			setParentModuleState(detail.moduleId, {
				selectedForloop: detail.id,
				selectedForloopIndex: detail.index,
				selectedForLoopSetManually: true
			})

			await tick()

			await refreshGlobal?.(prefixedId, false, rootJobId)
		} else {
			setParentModuleState(detail.moduleId, {
				selectedForLoopSetManually: false
			})
		}
		if (selectedNode?.startsWith(AI_TOOL_CALL_PREFIX)) {
			const [, agentModuleId, toolCallIndex, _] = selectedNode.split('-')
			const parentLoopsPrefix = getParentLoopsPrefix(agentModuleId)
			toolCallStore?.addToolCallToLoad(parentLoopsPrefix + agentModuleId + '-' + toolCallIndex)
		}
	}

	$effect(() => {
		flowJobIds?.moduleId && untrack(() => onFlowModuleId())
	})
	$effect(() => {
		isForloopSelected && globalModuleStates && untrack(() => debounceLoadJobInProgress())
	})
	$effect(() => {
		jobId && untrack(() => updateJobId())
	})
	let isListJob = $derived(flowJobIds != undefined && Array.isArray(flowJobIds?.flowJobs))
	$effect(() => {
		if (isSelectedBranch) {
			let modId = flowJobIds?.moduleId
			if (modId) {
				let selectedForloop = getTopModuleStates?.[buildSubflowKey(modId, prefix)]?.selectedForloop
				untrack(() => {
					if (selectedForloop != forloop_selected) {
						forloop_selected = selectedForloop
					}
				})
			}
		}
	})
	let selected = $derived(isListJob ? 'sequence' : 'graph') as
		| 'sequence'
		| 'graph'
		| 'logs'
		| 'assets'

	let animateLogsTab = $state(false)

	let noLogs = $derived(graphTabOpen && !isNodeSelected)

	// The root viewer's module states hold every nested step, prefixed for subflows.
	let effectiveSelectedJobId = $derived(
		selectedJobId ?? localModuleStates?.[selectedNode ?? '']?.job_id
	)

	/**
	 * Returns a string like "forloopmodid1-{iter1}-forloopmodid2-{iter2}-forloopmodid3-{iter3}-"
	 * that can be used to prefix tool call store keys for nested tool calls.
	 */
	function getParentLoopsPrefix(modId: string) {
		if (job?.raw_flow) {
			const indices: string[] = []
			const parents = dfsPreviousResults(modId, { value: job?.raw_flow, summary: '' }, true)
			for (const parent of parents) {
				if (parent.value.type === 'forloopflow' || parent.value.type === 'whileloopflow') {
					const state = localModuleStates[parent.id]
					if (state?.selectedForloopIndex !== undefined) {
						indices.push(parent.id + '-' + state.selectedForloopIndex.toString())
					}
				}
			}
			indices.reverse()
			return indices.length > 0 ? indices.join('-') + '-' : ''
		}

		return ''
	}

	// Set all tabs content to the same height to prevent layout jumps
	let tabsHeight = $state({
		sequenceHeight: 0,
		logsHeight: 0,
		assetsHeight: 0,
		graphHeight: 0
	})

	let minTabHeight = $derived(
		Math.max(
			tabsHeight.sequenceHeight,
			tabsHeight.logsHeight,
			tabsHeight.assetsHeight,
			tabsHeight.graphHeight
		)
	)

	let failures = $derived(flowFailures(job?.flow_status))
	let continuedOnError = $derived(failures.continued)
	let caughtErrors = $derived(failures.caught)
</script>

{#snippet failureLinks(failures: { id: string; job: string }[])}
	<div class="flex flex-wrap gap-x-3 gap-y-1">
		<!-- A failure raised before its step's job was created (e.g. a branch predicate
		     error) carries the nil uuid, so entries are keyed by position. -->
		{#each failures as failure, i (i)}
			{#if isReplay || failure.job == NIL_JOB}
				<span>{failure.id}</span>
			{:else}
				<a
					rel="noreferrer"
					target="_blank"
					href={appendViewToken(`/run/${failure.job}?workspace=${job?.workspace_id}`)}
				>
					{failure.id}
					<ExternalLink size={12} class="inline-block" />
				</a>
			{/if}
		{/each}
	</div>
{/snippet}

<JobLoader workspaceOverride={workspaceId} {noLogs} noCode bind:this={jobLoader} />
{#if notAnonynmous}
	<Alert type="error" title="Required Auth">
		As a non logged in user, you can only see jobs ran by anonymous users like you
	</Alert>
{:else if job}
	<div class="flow-root w-full space-y-4 {wideResults ? '' : 'max-w-7xl px-4'} mx-auto">
		<!-- {#if innerModules.length > 0 && true}
			<h3 class="text-md leading-6 font-bold text-primay border-b pb-2">Flow result</h3>
		{:else}
			<div class="h-8" />
		{/if} -->
		{#if !isListJob && continuedOnError.length > 0}
			<Alert
				type="warning"
				size="xs"
				title="{continuedOnError.length}{failures.truncated
					? '+'
					: ''} step{continuedOnError.length > 1
					? 's'
					: ''} failed, the flow continued because of continue on error"
			>
				{@render failureLinks(continuedOnError)}
			</Alert>
		{/if}
		{#if !isListJob && failures.catchFailed.length > 0}
			<Alert type="warning" size="xs" title="Catch failed after an error in Try">
				The try/catch step failed with the error from Catch. Original error in Try:
				{@render failureLinks(failures.catchFailed)}
			</Alert>
		{/if}
		{#if !isListJob && caughtErrors.length > 0}
			<Alert
				type="info"
				size="xs"
				title="{caughtErrors.length}{failures.truncated ? '+' : ''} error{caughtErrors.length > 1
					? 's'
					: ''} caught by a try/catch step"
			>
				{@render failureLinks(caughtErrors)}
			</Alert>
		{/if}
		{#if isListJob}
			{#if render}
				<div class="w-full border rounded-sm bg-surface p-1 overflow-auto max-h-[90vh]">
					<DisplayResult
						workspaceId={isReplay ? undefined : job?.workspace_id}
						jobId={isReplay ? undefined : jobId}
						result_stream={job?.result_stream}
						result={jobResults}
						language={job?.language}
					/>
				</div>
			{/if}
		{:else if render && !hideFlowResult}
			<div class={'flex flex-col w-full'}>
				{#if showLogsWithResult && job}
					<!-- Side-by-side result and logs for simple jobs -->
					{#if job && showJobDetailHeader}
						<div class="mb-4">
							<JobDetailHeader {job} extraCompact />
						</div>
					{/if}
					<div class="grid grid-cols-2 grid-rows-[minmax(200px,400px)] gap-4 w-full">
						<!-- Result Column -->
						<div class="flex flex-col min-h-0">
							<h3 class="shrink-0 text-xs font-semibold text-emphasis mb-1">Result</h3>
							<div class="flex-1 min-h-0 overflow-auto rounded-md border bg-surface-tertiary p-4">
								{#if job !== undefined && (job.result_stream || (job.type == 'CompletedJob' && 'result' in job && job.result !== undefined))}
									<DisplayResult
										workspaceId={isReplay ? undefined : job?.workspace_id}
										result_stream={job.result_stream}
										jobId={isReplay ? undefined : job?.id}
										result={'result' in job ? job.result : undefined}
										language={job?.language}
										isTest={false}
									/>
								{:else if job}
									<div
										class="w-full h-full flex items-center justify-center text-secondary text-sm"
									>
										No output is available yet
									</div>
								{:else}
									<div class="w-full h-full flex items-center justify-center">
										<div class="animate-spin rounded-full h-8 w-8 border-b-2 border-primary"></div>
									</div>
								{/if}
							</div>
						</div>

						<!-- Logs Column -->
						<div class="flex flex-col min-h-0">
							<h3 class="shrink-0 text-xs font-semibold text-emphasis mb-1">Logs</h3>
							<div class="flex-1 min-h-0 overflow-auto rounded-md border bg-surface-tertiary">
								<LogViewer
									jobId={isReplay ? undefined : job.id}
									download={!isReplay}
									duration={job?.['duration_ms']}
									mem={job?.['mem_peak']}
									isLoading={job?.['running'] == false}
									content={job?.logs}
									tag={job?.tag}
								/>
							</div>
						</div>
					</div>
				{:else}
					<!-- Default single-column result -->
					<h3 class="text-xs font-semibold text-emphasis mb-1">Result</h3>
					<div class="flex-1 overflow-auto rounded-md border bg-surface-tertiary p-4 max-h-screen">
						{#if job !== undefined && (job.result_stream || (job.type == 'CompletedJob' && 'result' in job && job.result !== undefined))}
							<DisplayResult
								workspaceId={isReplay ? undefined : job?.workspace_id}
								result_stream={job.result_stream}
								jobId={isReplay ? undefined : job?.id}
								result={'result' in job ? job.result : undefined}
								language={job?.language}
								isTest={false}
							/>
						{:else if job}
							<div class="w-full h-full flex items-center justify-center text-secondary text-sm">
								No output is available yet
							</div>
						{:else}
							<div class="w-full h-full flex items-center justify-center">
								<div class="animate-spin rounded-full h-8 w-8 border-b-2 border-primary"></div>
							</div>
						{/if}
					</div>
				{/if}
			</div>
		{/if}
		{#if render && !hideRunTabs}
			{#if innerModules && innerModules.length > 0 && !isListJob}
				<Tabs
					class="mx-auto pt-2 {wideResults ? '' : 'max-w-7xl'}"
					bind:selected
					on:selected={(e) => logFeatureUsage('flow_run', 'tab', { key: e.detail })}
				>
					<Tab value="graph" label="Graph" />
					<Tab
						value="logs"
						class={animateLogsTab
							? 'animate-pulse animate-duration-1000 bg-surface-inverse text-primary-inverse'
							: ''}
						label="Logs"
					/>

					<Tab value="sequence" label="Details" />
					<Tab value="assets" label="Assets" />
				</Tabs>
			{:else}
				<div class="h-[30px]"></div>
			{/if}
		{/if}
		<div
			class="{selected != 'sequence' ? 'hidden' : ''} max-w-7xl mx-auto"
			bind:clientHeight={tabsHeight.sequenceHeight}
			style="min-height: {minTabHeight}px"
		>
			{#if isListJob}
				<h3 class="text-md leading-6 font-bold text-primary border-b mb-4">
					Subflows ({flowJobIds?.flowJobs.length})
				</h3>
				<div class="overflow-auto max-h-1/2">
					{#each flowJobIds?.flowJobs ?? [] as loopJobId, j (loopJobId)}
						{#if render && j + subflowsSize + 1 == (flowJobIds?.flowJobs.length ?? 0)}
							<Button variant="default" on:click={() => (subflowsSize += 500)}
								>Load 500 more...</Button
							>
						{/if}
						{#if render && (j + subflowsSize + 1 > (flowJobIds?.flowJobs.length ?? 0) || forloop_selected == loopJobId)}
							<Button
								variant={forloop_selected === loopJobId ? 'contained' : 'border'}
								color={flowJobIds?.flowJobsSuccess?.[j] === false
									? 'red'
									: forloop_selected === loopJobId
										? 'dark'
										: 'light'}
								btnClasses="w-full flex justify-start"
								on:click={async () => {
									let storedJob = storedListJobs[j]
									if (!storedJob && !isReplay) {
										storedJob = await JobService.getJob({
											workspace: workspaceId ?? $operatingWorkspace ?? '',
											id: loopJobId,
											noLogs: true,
											noCode: true
										})
										storedListJobs[j] = storedJob
									}
									if (storedJob) {
										innerJobLoaded(storedJob, j, true, false)
									}
								}}
								endIcon={{
									icon: ChevronDown,
									classes: forloop_selected == loopJobId ? '!rotate-180' : ''
								}}
							>
								<span class="truncate font-mono">
									#{j + 1}:
									{#if flowJobIds?.flowJobsLabels?.[j]}
										{flowJobIds.flowJobsLabels[j]} <span class="text-hint">{loopJobId}</span>
									{:else}
										{loopJobId}
									{/if}
								</span>
							</Button>
						{/if}
						{#if forloop_selected == loopJobId || innerModule?.type == 'branchall'}
							{@const forloopIsSelected =
								forloop_selected == loopJobId ||
								(innerModule?.type != 'forloopflow' && innerModule?.type != 'whileloopflow')}
							{@const forLoopStoreKeyPrefix =
								innerModule?.type == 'forloopflow' || innerModule?.type == 'whileloopflow'
									? (flowJobIds?.moduleId ?? '') + '-' + j + '-'
									: ''}
							<!-- <LogId id={loopJobId} /> -->
							<div class="border p-6" class:hidden={forloop_selected != loopJobId}>
								<FlowStatusViewerInner
									topModuleStates={getTopModuleStates}
									{refreshGlobal}
									isSelectedBranch={isSelectedBranch && forloopIsSelected}
									updateRecursiveRefreshFn={updateRecursiveRefreshInner}
									job={storedListJobs[j]}
									initialJob={storedListJobs[j]}
									globalModuleStates={forloopIsSelected
										? [localModuleStates, ...globalModuleStates]
										: []}
									globalDurationStatuses={[localDurationStatuses, ...globalDurationStatuses]}
									{prefix}
									subflowParentsGlobalModuleStates={forloopIsSelected
										? subflowParentsGlobalModuleStates
										: []}
									{subflowParentsDurationStatuses}
									{updateGlobalRefresh}
									render={forloop_selected == loopJobId && selected == 'sequence' && render}
									isForloopSelected={forloop_selected == loopJobId &&
										(innerModule?.type == 'forloopflow' || innerModule?.type == 'whileloopflow')}
									reducedPolling={reducedPolling ||
										(!!flowJobIds?.flowJobs.length && flowJobIds?.flowJobs.length > 20)}
									{workspaceId}
									jobId={loopJobId}
									onJobsLoaded={({ job, force }) => {
										storedListJobs[j] = job
										innerJobLoaded(job, j, false, force)
									}}
									{onResultStreamUpdate}
									graphTabOpen={selected == 'graph' && graphTabOpen}
									selectedJobId={effectiveSelectedJobId}
									isNodeSelected={forloop_selected == loopJobId}
									toolCallStore={{
										getStoredToolCallJob: (storeKey: string) =>
											toolCallStore?.getStoredToolCallJob(forLoopStoreKeyPrefix + storeKey),
										setStoredToolCallJob: (storeKey: string, job: Job) =>
											toolCallStore?.setStoredToolCallJob(forLoopStoreKeyPrefix + storeKey, job),
										getLocalToolCallJobs: (prefix: string) =>
											toolCallStore?.getLocalToolCallJobs(forLoopStoreKeyPrefix + prefix) ?? {},
										addToolCallToLoad: (storeKey: string) =>
											toolCallStore?.addToolCallToLoad(forLoopStoreKeyPrefix + storeKey),
										isToolCallToBeLoaded: (storeKey: string) =>
											toolCallStore?.isToolCallToBeLoaded(forLoopStoreKeyPrefix + storeKey) ?? false
									}}
									showLogsWithResult
									showJobDetailHeader
								/>
							</div>
						{/if}
					{/each}
				</div>
			{:else if innerModules && innerModules.length > 0 && ((job.raw_flow?.modules.length ?? 0) > 0 || innerModules[0]?.id == 'preprocessor')}
				{@const hasPreprocessor = innerModules[0]?.id == 'preprocessor' ? 1 : 0}
				{@const isPreprocessorOnly = hasPreprocessor && (job.raw_flow?.modules.length ?? 0) === 0}
				<!-- if the flow is preprocessor only, we should only display the first innerModule: the second one is a placeholder added when running empty flows -->
				{@const modules = isPreprocessorOnly ? [innerModules[0]] : (innerModules ?? [])}
				<ul class="w-full">
					<h3 class="text-md leading-6 font-bold text-primary border-b mb-4 py-2">
						Step-by-step
					</h3>

					{#each modules as mod, i}
						{#if render}
							<div class="line w-8 h-10"></div>
							<h3 class="text-primary mb-2 w-full">
								{#if mod.id === 'preprocessor'}
									Preprocessor module
								{:else if job?.raw_flow?.modules && i < job?.raw_flow?.modules.length + hasPreprocessor}
									Step
									<span class="font-medium text-primary">
										{i + 1 - hasPreprocessor}
									</span>
									out of
									<span class="font-medium text-primary">{job?.raw_flow?.modules.length}</span>
									{#if job.raw_flow?.modules[i]?.summary}
										: <span class="font-medium text-primary">
											{job.raw_flow?.modules[i]?.summary ?? ''}
										</span>
									{/if}
								{:else}
									Failure module
								{/if}
							</h3>
							<div class="line w-8 h-10"></div>
						{/if}
						<li class="w-full border p-6 space-y-2 bg-blue-50/50 dark:bg-frost-900/50">
							{#if render && selected == 'sequence'}
								{@render failedAttempts(localModuleStates[mod.id ?? '']?.failed_retries ?? [])}
							{/if}
							{#if ['InProgress', 'Success', 'Failure'].includes(mod.type)}
								{#if job.raw_flow?.modules[i]?.value.type == 'flow'}
									<FlowStatusViewerInner
										topModuleStates={getTopModuleStates}
										{isSelectedBranch}
										{refreshGlobal}
										updateRecursiveRefreshFn={updateRecursiveRefreshInner}
										globalModuleStates={[]}
										{updateGlobalRefresh}
										globalDurationStatuses={[]}
										prefix={buildPrefix(prefix, mod.id ?? '')}
										subflowParentsGlobalModuleStates={[
											localModuleStates,
											...globalModuleStates,
											...subflowParentsGlobalModuleStates
										]}
										subflowParentsDurationStatuses={[
											localDurationStatuses,
											...globalDurationStatuses,
											...subflowParentsDurationStatuses
										]}
										render={selected == 'sequence' && render}
										{workspaceId}
										jobId={pickedAttempt(mod) ?? mod.job ?? ''}
										{reducedPolling}
										isSubflow
										onJobsLoaded={({ job, force }) => {
											onJobsLoadedInner(mod, job, force)
										}}
										{onResultStreamUpdate}
										graphTabOpen={selected == 'graph' && graphTabOpen}
										selectedJobId={effectiveSelectedJobId}
										isNodeSelected={false}
									/>
								{:else if mod.type == 'Success' && !mod.flow_jobs?.length && mod.job == NIL_JOB}
									<div class="text-secondary">No step ran: the loop or chosen branch is empty</div>
								{:else if mod.job == NIL_JOB && deniedApprovalId != undefined && innerModules[i - 1]?.id == deniedApprovalId}
									<div class="text-secondary"
										>Not run: the approval before this step was denied or timed out</div
									>
								{:else}
									{#if mod.caught_job && !pickedAttempt(mod)}
										{#if render && selected == 'sequence'}
											<h4 class="text-xs font-semibold text-emphasis">Try (failed)</h4>
										{/if}
										<FlowStatusViewerInner
											topModuleStates={getTopModuleStates}
											{refreshGlobal}
											updateRecursiveRefreshFn={updateRecursiveRefreshInner}
											globalModuleStates={[localModuleStates, ...globalModuleStates]}
											globalDurationStatuses={[localDurationStatuses, ...globalDurationStatuses]}
											render={selected == 'sequence' && render}
											{workspaceId}
											{prefix}
											{updateGlobalRefresh}
											{subflowParentsGlobalModuleStates}
											{subflowParentsDurationStatuses}
											{isSelectedBranch}
											jobId={mod.caught_job}
											{reducedPolling}
											graphTabOpen={selected == 'graph' && graphTabOpen}
											selectedJobId={effectiveSelectedJobId}
											isNodeSelected={false}
											{toolCallStore}
										/>
										{#if render && selected == 'sequence'}
											<h4 class="text-xs font-semibold text-emphasis">Catch</h4>
										{/if}
									{/if}
									<FlowStatusViewerInner
										topModuleStates={getTopModuleStates}
										{refreshGlobal}
										updateRecursiveRefreshFn={updateRecursiveRefreshInner}
										globalModuleStates={[localModuleStates, ...globalModuleStates]}
										globalDurationStatuses={[localDurationStatuses, ...globalDurationStatuses]}
										render={selected == 'sequence' && render}
										{workspaceId}
										{prefix}
										{updateGlobalRefresh}
										{subflowParentsGlobalModuleStates}
										{subflowParentsDurationStatuses}
										{isSelectedBranch}
										jobId={pickedAttempt(mod) ?? innerViewerJobId(mod)}
										{reducedPolling}
										innerModule={mod.flow_jobs ? job.raw_flow?.modules[i]?.value : undefined}
										flowJobIds={mod.flow_jobs
											? {
													moduleId: mod.id ?? '',
													flowJobs: mod.flow_jobs,
													flowJobsSuccess: mod.flow_jobs_success ?? [],
													flowJobsLabels: mod.flow_jobs_labels,
													flowJobsDuration: mod.flow_jobs_duration,
													length: mod.iterator?.itered_len ?? mod.flow_jobs.length,
													branchall: job?.raw_flow?.modules?.[i]?.value?.type == 'branchall'
												}
											: undefined}
										onJobsLoaded={({ job, force }) => {
											onJobsLoadedInner(mod, job, force)
										}}
										loadExtraLogs={(logs) => {
											setModuleState(mod.id ?? '', {
												logs
											})
										}}
										{onResultStreamUpdate}
										graphTabOpen={selected == 'graph' && graphTabOpen}
										selectedJobId={effectiveSelectedJobId}
										isNodeSelected={effectiveSelectedJobId == mod.job}
										{toolCallStore}
										showLogsWithResult={['script', 'rawscript'].includes(
											job.raw_flow?.modules[i]?.value?.type ?? ''
										)}
										showJobDetailHeader={['script', 'rawscript'].includes(
											job.raw_flow?.modules[i]?.value?.type ?? ''
										)}
									/>
									{#if mod.agent_actions && mod.agent_actions.length > 0 && mod.id}
										{@const storeKeyPrefix = getParentLoopsPrefix(mod.id)}
										{#each mod.agent_actions as agentAction, j}
											{#if agentAction.type === 'tool_call'}
												{@const toolCallId = getToolCallId(j, mod.id, agentAction.module_id)}
												{@const localToolCallKey = mod.id + '-' + j}
												{@const storeKey = storeKeyPrefix + localToolCallKey}
												{@const storedToolCallJob = toolCallStore?.getStoredToolCallJob(storeKey)}
												{@const isSelected = localToolCallKey === selectedToolCall}
												<Button
													variant={isSelected ? 'contained' : 'border'}
													color={mod.agent_actions_success?.[j] === false
														? 'red'
														: isSelected
															? 'dark'
															: 'light'}
													btnClasses="w-full flex justify-start"
													on:click={async () => {
														if (isSelected) {
															selectedToolCall = undefined
														} else {
															selectedToolCall = localToolCallKey
														}
													}}
													endIcon={{
														icon: ChevronDown,
														classes: isSelected ? '!rotate-180' : ''
													}}
												>
													<span class="truncate font-mono">
														Tool call: {agentAction.function_name}
													</span>
												</Button>
												{#if isSelected || storedToolCallJob || toolCallStore?.isToolCallToBeLoaded(storeKey)}
													<FlowStatusViewerInner
														topModuleStates={getTopModuleStates}
														{refreshGlobal}
														updateRecursiveRefreshFn={updateRecursiveRefreshInner}
														globalModuleStates={[localModuleStates, ...globalModuleStates]}
														globalDurationStatuses={[
															localDurationStatuses,
															...globalDurationStatuses
														]}
														render={selected == 'sequence' && render && isSelected}
														{workspaceId}
														{prefix}
														{updateGlobalRefresh}
														{subflowParentsGlobalModuleStates}
														{subflowParentsDurationStatuses}
														{isSelectedBranch}
														jobId={agentAction.job_id}
														job={storedToolCallJob}
														initialJob={storedToolCallJob}
														{reducedPolling}
														onJobsLoaded={({ job, force }) => {
															toolCallStore?.setStoredToolCallJob(storeKey, job)
															onJobsLoadedInner({ id: toolCallId } as FlowStatusModule, job, force)
														}}
														loadExtraLogs={(logs) => {
															setModuleState(toolCallId, {
																logs
															})
														}}
														{onResultStreamUpdate}
														graphTabOpen={selected == 'graph' && graphTabOpen}
														isNodeSelected={localModuleStates?.[toolCallId]?.job_id ==
															agentAction.job_id}
													/>
												{/if}
											{/if}
										{/each}
									{/if}
								{/if}
							{:else}
								<ModuleStatus
									type={mod.type}
									scheduled_for={localModuleStates?.[mod.id ?? '']?.scheduled_for}
									waiting_reason={localModuleStates?.[mod.id ?? '']?.waiting_reason}
									concurrency_key={localModuleStates?.[mod.id ?? '']?.concurrency_key}
									held_since={localModuleStates?.[mod.id ?? '']?.held_since}
									approval_wait={localModuleStates?.[mod.id ?? '']?.approval_wait}
								/>
							{/if}
						</li>
					{/each}
				</ul>
			{:else}
				<div class="p-2 text-primary text-sm italic">Empty flow</div>
			{/if}
		</div>
		{#if selected == 'logs' && render}
			<div
				class="mx-auto overflow-auto"
				bind:clientHeight={tabsHeight.logsHeight}
				style="min-height: {minTabHeight}px"
			>
				{#if !hideDownloadLogs && !isReplay && job?.id}
					{@const logsApiPath = appendViewToken(
						apiPath`/w/${workspace}/jobs_u/get_flow_all_logs/${job.id}`
					)}
					{@const logsName = `windmill_flow_logs_${job.id}.txt`}
					<div class="flex justify-end p-1">
						{#if shouldDownloadViaClient()}
							<Button
								on:click={() => downloadViaClient(logsApiPath, logsName)}
								color="light"
								size="xs"
								startIcon={{ icon: Download }}
							>
								Download all logs
							</Button>
						{:else}
							<Button
								href="/api{logsApiPath}"
								download={logsName}
								color="light"
								size="xs"
								startIcon={{ icon: Download }}
							>
								Download all logs
							</Button>
						{/if}
					</div>
				{/if}
				<FlowLogViewerWrapper
					{job}
					{localModuleStates}
					{localDurationStatuses}
					{workspaceId}
					{render}
					{onSelectedIteration}
				/>
			</div>
		{:else if selected == 'assets' && render}
			<div
				class="p-2"
				bind:clientHeight={tabsHeight.assetsHeight}
				style="min-height: {minTabHeight}px"
			>
				<JobAssetsViewer {job} />
			</div>
		{/if}
	</div>
	{#if render}
		{#if job.raw_flow && !isListJob}
			<div
				class="{selected != 'graph' ? 'hidden' : ''} grow mt-4 {fillHeight ? 'min-h-0' : ''}"
				bind:clientHeight={tabsHeight.graphHeight}
				style={fillHeight ? undefined : `min-height: ${minTabHeight}px`}
			>
				<div class="border h-full rounded-md" bind:clientHeight={wrapperHeight}>
					<Splitpanes>
						<Pane bind:size={graphPaneSize} minSize={30}>
							<div class="bg-surface-secondary h-full {fillHeight ? '' : 'max-h-[1200px]'}">
								<FlowGraphV2
									{selectionManager}
									triggerNode={true}
									download={!hideDownloadInGraph}
									minHeight={wrapperHeight}
									maxHeight={fillHeight ? wrapperHeight : undefined}
									fitOnLoad={fillHeight}
									outerDivClass={fillHeight ? '' : 'max-h-[1200px]'}
									success={jobId != undefined && isSuccess(job?.['success'])}
									flowModuleStates={localModuleStates}
									runDone={job?.type === 'CompletedJob'}
									bind:expandedSubflows
									onSelect={onGraphSelect}
									{onSelectedIteration}
									earlyStop={job.raw_flow?.skip_expr !== undefined}
									cache={job.raw_flow?.cache_ttl !== undefined}
									modules={job.raw_flow?.modules ?? []}
									linkedToolsPath={`job:${job?.id ?? ''}`}
									notes={notesProp ?? job.raw_flow?.notes ?? []}
									groups={groupsProp ?? job.raw_flow?.groups}
									failureModule={job.raw_flow?.failure_module}
									preprocessorModule={job.raw_flow?.preprocessor_module}
									allowSimplifiedPoll={false}
									{workspace}
								/>
							</div>
						</Pane>
						{#if detailsOpen}
							<Pane bind:size={detailsPaneSize} minSize={25} class="!overflow-visible">
								<!-- A fixed height, not a cap: the node status content fills it through h-full, which
							     resolves only against a definite height -->
								<div
									class="pt-1 flex flex-col relative {fillHeight ? '' : 'h-[1200px]'}"
									style={fillHeight ? `height: ${wrapperHeight}px` : undefined}
								>
									<div class={closableDetails ? 'flex items-center shrink-0 pr-1' : 'contents'}>
										<Tabs
											bind:selected={rightColumnSelect}
											wrapperClass={closableDetails ? 'grow min-w-0' : 'shrink-0'}
										>
											{#if !hideTimeline}
												<Tab
													value="timeline"
													label="Timeline"
													class={closableDetails ? 'px-0' : ''}
												/>
											{/if}
											<Tab
												value="node_status"
												label={closableDetails ? 'Status' : 'Node status'}
												class={closableDetails ? 'px-0' : ''}
											/>
											{#if !hideNodeDefinition}
												<Tab
													value="node_definition"
													label={closableDetails ? 'Code' : 'Node definition'}
													class={closableDetails ? 'px-0' : ''}
												/>
											{/if}
											{#if Object.keys(job?.flow_status?.user_states ?? {}).length > 0}
												<Tab value="user_states" label="User States" />
											{/if}
											<Tab
												value="tracing"
												label={closableDetails ? 'Traces' : 'Tracing'}
												class={closableDetails ? 'px-0' : ''}
											/>
										</Tabs>
										{#if closableDetails}
											<Button
												variant="subtle"
												unifiedSize="sm"
												iconOnly
												startIcon={{ icon: X }}
												aria-label="Close details"
												onclick={() => {
													selectedNode = undefined
													detailsDismissed = true
												}}
											/>
										{/if}
									</div>
									<div class="overflow-auto grow min-h-0">
										{#if rightColumnSelect == 'timeline'}
											<FlowTimeline
												{localModuleStates}
												{onSelectedIteration}
												selfWaitTime={job?.self_wait_time_ms}
												aggregateWaitTime={job?.aggregate_wait_time_ms}
												flowDone={job?.['success'] != undefined}
												compact={closableDetails}
												bind:this={flowTimeline}
												flowModules={allModulesForTimeline(
													job?.raw_flow?.modules ?? [],
													expandedSubflows ?? {}
												)}
												buildSubflowKey={(key) => buildSubflowKey(key, prefix)}
												durationStatuses={localDurationStatuses}
											/>
										{:else if rightColumnSelect == 'node_status'}
											<div class="p-4 h-full flex flex-col gap-6">
												{#if selectedNode?.startsWith(AI_TOOL_MESSAGE_PREFIX)}
													{@const [, agentModuleId, toolCallIndex] = selectedNode.split('-')}
													{@const agentNode = localModuleStates?.[agentModuleId]}
													{@const actionIndex = parseInt(toolCallIndex)}
													{@const messageContent = getAgentActionContent(
														agentNode?.result,
														actionIndex
													)}
													{#if messageContent !== undefined && typeof messageContent === 'string'}
														<div>
															<div class="text-xs text-emphasis font-semibold mb-1">Message</div>
															<div class="border rounded p-2 overflow-auto max-h-[500px]">
																<GfmMarkdown md={messageContent} />
															</div>
														</div>
													{:else}
														<div class="pt-2 pb-4">
															<Alert
																type="info"
																title="Message output is available on the AI agent node"
															/>
														</div>
													{/if}
												{:else if selectedNode?.startsWith(AI_MCP_TOOL_CALL_PREFIX)}
													{@const [, agentModuleId, toolCallIndex] = selectedNode.split('-')}
													{@const agentNode = localModuleStates?.[agentModuleId]}
													{@const agentActions = agentNode?.agent_actions}
													{@const mcpActionIndex = parseInt(toolCallIndex)}
													{@const mcpAction =
														agentActions &&
														mcpActionIndex >= 0 &&
														mcpActionIndex < agentActions.length
															? agentActions[mcpActionIndex]
															: undefined}
													{#if mcpAction?.type === 'mcp_tool_call' && agentNode?.result?.messages}
														{@const message = agentNode.result.messages.find(
															(m: { agent_action?: { call_id?: string }; content?: any }) =>
																m.agent_action?.call_id === mcpAction.call_id
														)}
														<McpToolCallDetails
															functionName={mcpAction.function_name}
															args={mcpAction.arguments ?? {}}
															result={message?.content}
															type="Success"
															workspaceId={job?.workspace_id}
														/>
													{/if}
												{:else if selectedNode?.startsWith(AI_WEBSEARCH_PREFIX)}
													<Alert type="info" title="Web search was used in this step" />
												{:else if selectedNode?.startsWith(AI_APPROVAL_PREFIX) || selectedNode?.startsWith(AI_QUESTION_PREFIX)}
													{@const [, agentModuleId, actionIndex] = selectedNode.split('-')}
													{@const agentNode = localModuleStates?.[agentModuleId]}
													{@const approvalIndex = parseInt(actionIndex)}
													{@const approval = agentNode?.agent_actions?.[approvalIndex]}
													{#if (approval?.type === 'approval' || approval?.type === 'question') && agentNode?.job_id}
														<div class="p-4">
															<!-- One form per request: its answered state must not carry over to the next. -->
															{#key `${agentNode.job_id}-${approval.call_id}`}
																<AgentApprovalRequest
																	workspaceId={job.workspace_id ?? ''}
																	agentJobId={agentNode.job_id}
																	request={approval}
																	pending={job.type === 'QueuedJob' &&
																		agentNode?.agent_actions_success?.[approvalIndex] === undefined}
																/>
															{/key}
														</div>
													{/if}
												{:else if selectedNode}
													{@const node = localModuleStates[selectedNode]}
													{#if selectedNode == 'end'}
														<FlowJobResult
															tagLabel={customUi?.tagLabel}
															workspaceId={isReplay ? undefined : job?.workspace_id}
															jobId={isReplay ? undefined : job?.id}
															runKey={job?.id}
															filename={job.id}
															loading={job['running']}
															tag={job?.tag}
															col
															result={job['result']}
															logs={job.logs ?? ''}
															downloadLogs={!hideDownloadLogs && !isReplay}
														/>
													{:else if selectedNode == 'start'}
														{#if job.args}
															<JobArgs
																id={isReplay ? undefined : job.id}
																workspace={isReplay
																	? undefined
																	: (job.workspace_id ?? $operatingWorkspace ?? 'no_w')}
																args={job.args}
															/>
														{:else}
															<p class="text-secondary">No arguments</p>
														{/if}
													{:else if node}
														{#if node.flow_jobs_results}
															<div>
																<span class="pl-1 text-emphasis text-xs font-medium"
																	>Result of step as collection of all subflows</span
																>
																<div class="overflow-auto max-h-[200px] p-2">
																	<DisplayResult
																		workspaceId={isReplay ? undefined : job?.workspace_id}
																		result={node.flow_jobs_results}
																		nodeId={selectedNode}
																		jobId={isReplay ? undefined : job?.id}
																		language={job?.language}
																	/>
																</div>
															</div>
														{/if}
														<div class="flex flex-col gap-2 flex-1 min-h-0">
															{#if node.flow_jobs_results}
																<span class="pl-1 text-xs font-medium text-emphasis pt-4"
																	>Selected subflow</span
																>
															{/if}
															<div class="flex flex-col gap-6 flex-1 min-h-0">
																<div class="flex flex-col gap-6">
																	<div class="flex gap-2 min-w-0 w-full items-center">
																		<ModuleStatus
																			type={node.type}
																			scheduled_for={node.scheduled_for}
																			waiting_reason={node.waiting_reason}
																			concurrency_key={node.concurrency_key}
																			held_since={node.held_since}
																			approval_wait={node.approval_wait}
																			skipped={node.skipped}
																		/>
																		{#if node.duration_ms}
																			<Badge>
																				<Hourglass class="mr-2" size={10} />
																				{msToCompactDuration(node.duration_ms)}
																			</Badge>
																		{/if}
																		{#if node.job_id && !isReplay}
																			<div class="grow w-full flex flex-row-reverse">
																				<a
																					class="text-right text-xs"
																					rel="noreferrer"
																					target="_blank"
																					href="/run/{node.job_id ??
																						''}?workspace={job?.workspace_id}"
																				>
																					{truncateRev(node.job_id ?? '', 10)}
																					<ExternalLink size={12} class="inline-block" />
																				</a>
																			</div>
																		{/if}
																	</div>
																	{#if !node.isListJob}
																		<div>
																			<div class="text-xs text-emphasis font-semibold mb-1"
																				>Inputs</div
																			>
																			<JobArgs
																				id={isReplay ? undefined : node.job_id}
																				workspace={isReplay
																					? undefined
																					: (job.workspace_id ?? $operatingWorkspace ?? 'no_w')}
																				args={node.args}
																			/>
																		</div>
																	{/if}
																	{#if node.workflow_as_code_status}
																		<div>
																			<div class="text-xs text-emphasis font-semibold mb-1"
																				>Workflow timeline</div
																			>
																			<WorkflowTimeline
																				flow_status={asWorkflowStatus(node.workflow_as_code_status)}
																				flowDone={node.type === 'Success' ||
																					node.type === 'Failure'}
																				stepResults={getStepResults(node.workflow_as_code_status)}
																				result={node.result}
																				success={node.type === 'Success'}
																				jobId={node.job_id}
																			/>
																		</div>
																	{/if}
																</div>
																<FlowJobResult
																	tagLabel={customUi?.tagLabel}
																	workspaceId={isReplay ? undefined : job?.workspace_id}
																	jobId={isReplay ? undefined : node.job_id}
																	runKey={node.job_id}
																	loading={node.type != 'Success' && node.type != 'Failure'}
																	waitingForExecutor={node.type == 'WaitingForExecutor'}
																	refreshLog={node.type == 'InProgress'}
																	col
																	result_stream={resultStreams[node.job_id ?? '']}
																	result={node.result}
																	tag={node.tag}
																	logs={node.logs}
																	downloadLogs={!hideDownloadLogs && !isReplay}
																/>
															</div>
														</div>
													{:else}
														<p class="p-2 text-primary italic"
															>The execution of this node has no information attached to it. The job
															likely did not run yet</p
														>
													{/if}
												{:else}<p class="text-secondary text-xs italic"
														>Select a node to see its details here</p
													>{/if}
											</div>
										{:else if rightColumnSelect == 'node_definition'}
											{@const node = selectedNode ? localModuleStates[selectedNode] : undefined}
											<FlowGraphViewerStep
												{stepDetail}
												{subflowPathChain}
												jobScriptHash={node?.script_hash}
											/>
										{:else if rightColumnSelect == 'user_states'}
											<div class="p-2">
												<JobArgs argLabel="Key" args={job?.flow_status?.user_states ?? {}} />
											</div>
										{:else if rightColumnSelect == 'tracing'}
											{@const node = selectedNode ? localModuleStates[selectedNode] : undefined}
											{#if isReplay}
												<div class="p-4 text-secondary text-xs italic"
													>HTTP request traces are not included in recordings</div
												>
											{:else if node?.job_id}
												<JobOtelTraces jobId={node.job_id} />
											{:else}
												<div class="p-4 text-secondary text-xs italic"
													>Select a node with a job to see HTTP request traces</div
												>
											{/if}
										{/if}
									</div>
								</div>
							</Pane>
						{/if}
					</Splitpanes>
				</div>
			</div>
		{/if}
	{/if}
{:else}
	<Skeleton layout={[[15], 1, [70]]}></Skeleton>
{/if}

{#snippet failedAttempts(attempts: string[])}
	{#each attempts as failedRetry, j (failedRetry)}
		{@const selectedAttempt = retry_selected}
		<Button
			variant="subtle"
			selected={selectedAttempt === failedRetry}
			unifiedSize="sm"
			btnClasses="w-full flex justify-start gap-2"
			onClick={() => (retry_selected = selectedAttempt == failedRetry ? '' : failedRetry)}
			endIcon={{
				icon: ChevronDown,
				classes: selectedAttempt == failedRetry ? '!rotate-180' : ''
			}}
		>
			<span class="inline-block w-2 h-2 rounded-full shrink-0 bg-red-500"></span>
			<span class="text-xs">Attempt {j + 1}</span>
			<span class="text-2xs text-secondary font-mono">{truncateRev(failedRetry, 10)}</span>
		</Button>

		<!-- A past attempt is viewed on its own: an attempt of a subflow step is a flow whose
		     steps share ids with this flow's, so neither its states nor its loop selections
		     (kept in the top states) may reach this graph. -->
		<div class="border p-6" class:hidden={selectedAttempt != failedRetry}>
			<FlowStatusViewerInner
				{refreshGlobal}
				isSelectedBranch={isSelectedBranch && selectedAttempt == failedRetry}
				{updateGlobalRefresh}
				updateRecursiveRefreshFn={updateRecursiveRefreshInner}
				globalModuleStates={[]}
				globalDurationStatuses={[]}
				{prefix}
				render={failedRetry == selectedAttempt}
				{reducedPolling}
				{workspaceId}
				jobId={failedRetry}
				{onResultStreamUpdate}
				graphTabOpen={selected == 'graph' && graphTabOpen}
				selectedJobId={effectiveSelectedJobId}
				isNodeSelected={selectedAttempt == failedRetry}
			/>
		</div>
	{/each}
{/snippet}

<style>
	.line {
		background: repeating-linear-gradient(to bottom, transparent 0 4px, #bbb 4px 8px) 50%/1px 100%
			no-repeat;
	}
</style>
