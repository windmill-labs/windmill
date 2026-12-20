import { getContext, setContext, tick } from 'svelte'
import { SvelteMap } from 'svelte/reactivity'
import { resource } from 'runed'
import { get, type Readable, type Writable } from 'svelte/store'
import { deepEqual } from 'fast-equals'
import type { Schema } from '$lib/common'
import { draftBranchMatch } from '../flowRunBranches'
import type { InputSchema } from '$lib/components/runs/inputFields'
import {
	ApiError,
	JobService,
	type CompletedJob,
	type FlowModule,
	type Job,
	type RestartedFrom
} from '$lib/gen'
import { sendUserToast } from '$lib/toast'
import { apiErrorMessage, type StateStore } from '$lib/utils'
import { previewOnBehalfOf } from '$lib/utils/previewOnBehalfOf'
import { capabilitiesInWorkspace } from '$lib/operatorWriteRights'
import { quickjsReady } from '$lib/utils/quickjsEval.svelte'
import type { DurationStatus, GraphModuleState } from '$lib/components/graph'
import {
	changedRunSettings,
	staleStepIds,
	stepRevision,
	stepsEditedSinceRun
} from '$lib/components/graph/flowRunEditedSteps'
import { describeStepChange } from '../stepReview'
import type { SelectionManager } from '$lib/components/graph/selectionUtils.svelte'
import type { ModulesTestStates } from '$lib/components/modulesTest.svelte'
import {
	coerceArgsToSchema,
	enforceDisabledDefaults,
	resetKeysToast
} from '$lib/components/job_args'
import { getEditorStoragePath } from '$lib/components/editorStoragePathContext'
import { processSecretArgs } from '$lib/components/secretArgUtils'
import type { StepHistoryLoader } from '$lib/components/stepHistoryLoader.svelte'
import { clearStepPreview, type FlowModuleState, type FlowState } from '../flowState'
import { collectAllFlowModuleIds, findModuleInFlow } from '../flowTree'
import { getPreviousIds, resultReferences } from '../previousResults'
import type { StepArgsProblem } from '../stepsInputArgs.svelte'
import type { ExtendedOpenFlow } from '../types'
import { runFlowPreview } from '../utils.svelte'
import { prepareFlowTestInputs } from './flowTestInputs'
import { matchesRestartScope } from './fromStep'
import { iterationCount, keptStepIds, restartOf, resumedStep } from './iterationRun'
import { listedRuns } from './listedRuns.svelte'
import { PreviewHistory } from './previewHistory'
import { stableStringify } from '$lib/persistedCache.svelte'
import { hash } from '$lib/components/apps/editor/commonAppUtils'
import { runLabel } from './runLabel'
import { matchesStepTest } from './runsOfFlow'
import { throughStep } from './throughStep'

export const FLOW_TEST_SESSION_KEY = 'FlowTestSession'

// Preview jobs omit the input schema. Only keep a fingerprint in browser storage:
// a form can contain sensitive defaults and a later draft can give a field a new meaning.
async function schemaRevision(schema: InputSchema | undefined) {
	if (!schema?.properties || !Object.keys(schema.properties).length) return
	try {
		return await hash(stableStringify(schema))
	} catch {
		return undefined
	}
}

/** The tab of a step's panel. A loop or a branch maps it onto its own tabs. */
export type FlowTestTab = 'inputs' | 'result' | 'settings'

/** What the run viewer takes to show another iteration of a loop, or to follow the newest again. */
export type IterationChoice =
	| { id: string; index: number; manuallySet: true; moduleId: string }
	| { manuallySet: false; moduleId: string }

type LoopResult = {
	flowJobId: string
	count: number
	status: 'running' | 'idle' | 'loading' | 'ready' | 'unavailable' | 'too-large'
	request?: ReturnType<typeof JobService.resultById>
}

type StepPreview = Pick<
	FlowModuleState,
	'previewResult' | 'previewArgs' | 'previewJobId' | 'previewSuccess' | 'previewLogs'
>

/** What the editor showed before a run was opened from Run history, to show it again after. */
type SetAsideResults = {
	runId: string | undefined
	job: Job | undefined
	closedRun: Job | undefined
	justTested: boolean
	moduleStates: Record<string, GraphModuleState>
	durationStatuses: Record<string, DurationStatus>
	loops: Map<string, LoopResult>
	slots: Map<string, StepPreview>
}

const INTERNAL_ARGS = ['_MODULES', '_TEMP_SCRIPT_REFS', '_wmill_skip_asset_dispatch']

/** A run's inputs as a person gave them, without the arguments the editor adds to a test run. */
export function withoutInternalArgs(args: Record<string, any> | undefined): Record<string, any> {
	return Object.fromEntries(
		Object.entries(args ?? {}).filter(([key]) => !INTERNAL_ARGS.includes(key))
	)
}

/**
 * The inputs with each one left unset given its schema default. The server does not apply a
 * flow's defaults, and the Input form fills them only once it is mounted.
 */
export function withSchemaDefaults(
	args: Record<string, any> | undefined,
	schema: unknown
): Record<string, any> {
	const filled = { ...(args ?? {}) }
	const properties = (schema as Schema | undefined)?.properties ?? {}
	for (const [name, property] of Object.entries(properties)) {
		if (filled[name] === undefined && property?.default != null) {
			// The schema is reactive state: `structuredClone` refuses its proxies.
			filled[name] = $state.snapshot(property.default)
		}
	}
	return filled
}

function isEmptyInput(value: unknown): boolean {
	return value === undefined || value === null || value === ''
}

// An input left empty and an input never set are the same input to the person comparing.
function comparableInputs(args: Record<string, any> | undefined): Record<string, any> {
	return JSON.parse(
		JSON.stringify(
			Object.fromEntries(
				Object.entries(withoutInternalArgs(args)).filter(([, value]) => !isEmptyInput(value))
			)
		)
	)
}

export type FlowTestSessionDeps = {
	flowStore: StateStore<ExtendedOpenFlow>
	flowStateStore: StateStore<FlowState>
	previewArgs: StateStore<Record<string, any>>
	pathStore: Readable<string>
	executionCount: Writable<number>
	modulesTestStates: ModulesTestStates
	stepHistoryLoader: StepHistoryLoader
	/** The workspace the editor acts on: a session's fork, else the navigation workspace. */
	workspace: () => string | undefined
	/** Who acts in that workspace: decides whether a run keeps the flow's run-as identity. */
	actingUser: () => Parameters<typeof previewOnBehalfOf>[0]
	onTestJob?: (e: { jobId: string }) => void
	/** Whether a test shortcut pressed now belongs to this editor: see `acceptsKeys`. */
	acceptsKeys?: (event: KeyboardEvent) => boolean
	/** Starts a run of the deployed flow instead of a preview of the draft: the flow's own page
	 *  runs what is deployed. Its runs are not tests, so this editor's history records none. */
	startRun?: (args: Record<string, any>) => Promise<string>
}

export type TestFlowScope =
	| { through?: string; restartedFrom?: never }
	| { through?: never; restartedFrom: RestartedFrom }

// Older partial tests only stored the endpoint. Use it to label an already matched job.
function savedEndpoints(workspace: string | undefined): Map<string, string> {
	try {
		return new Map(JSON.parse(sessionStorage.getItem(`flow-test-endpoints:${workspace}`) ?? '[]'))
	} catch {
		return new Map()
	}
}

/**
 * The runs of the flow being edited: the one on screen and the one the editor started.
 *
 * Every step shows one result: its pin, else its newest test or run. A flow run starting clears
 * the step tests, and a step test starting closes the finished run on screen, whose step states
 * stay in `moduleStates` as the steps' results. `flowStateStore`'s per-step slot
 * (`previewResult` and its siblings) holds the same newest result, and is what a test of a step
 * alone reads its `results.x` from.
 */
export class FlowTestSession {
	/** The run on screen. Undefined when the flow never ran, or when a step test closed it. */
	runId = $state<string | undefined>(undefined)
	/** Its full job, live while it runs. Undefined until it is loaded. */
	job = $state<Job | undefined>(undefined)
	// A preview stores the values but not the form. Keep this editor's snapshots by
	// job ID so later schema edits cannot relabel a previous test.
	readonly inputSchemas = new SvelteMap<string, InputSchema>()
	readonly stepTests = new SvelteMap<string, { revision?: string; inputs?: string }>()
	readonly recordingMetadata = new Map<string, { path: string; summary: string }>()
	readonly stepSchemas = new Map<string, Record<string, InputSchema>>()
	readonly #storagePath = getEditorStoragePath()
	readonly history = $derived(new PreviewHistory(this.workspace, this.#storagePath?.() ?? ''))
	#endpoints = $derived(savedEndpoints(this.workspace))

	testedThrough(jobId: string): string | undefined {
		return this.history.test(jobId)?.through ?? this.#endpoints.get(jobId)
	}

	stepChangedSinceTest(step: FlowModule, jobId?: string): boolean {
		const revision =
			jobId && (this.stepTests.get(jobId)?.revision ?? this.history.test(jobId)?.revision)
		return !!revision && revision !== stepRevision({ modules: [step] })
	}

	/** Its per-step states, written by the viewer `FlowTestSessionHost` mounts. */
	moduleStates = $state<Record<string, GraphModuleState>>({})
	#loops = new SvelteMap<string, LoopResult>()
	/** A test stays active until its watcher confirms it has stopped, even after cancellation. */
	startedRunId = $state<string | undefined>(undefined)
	readonly isRunning = $derived(this.startedRunId !== undefined)
	/** A test waits for the one in flight. The flow's own page runs the deployed flow, as often as
	 *  asked: a run waiting for an approval must not hold the next one. */
	get waitsForRun(): boolean {
		return this.isRunning && !this.#deps.startRun
	}
	cancelling = $state(false)
	/** Bumped when a run starts or ends: a list of runs reloads on it. */
	runsVersion = $state(0)
	openIteration = $state<{ step: string; jobId: string }>()

	recordIteration(step: string, jobId: string, index: number | undefined) {
		this.history.record(jobId, { step, iteration: { index } })
		this.runsVersion++
	}

	showIteration(step: string, jobId: string) {
		this.#historySelection++
		this.openIteration = { step, jobId }
	}
	/** The step panel's tab, held here so that it survives a new selection. */
	tab = $state<FlowTestTab>('inputs')
	/** Remember a preference across steps, without hiding a new script's editor. */
	showStepCode = $state<boolean>()
	/** The step whose settings tab was opened: `tab === 'settings'` counts for that step only. */
	settingsFor = $state<string | undefined>(undefined)
	/** Width of the runs column, in percent of the panel, kept across a remount of the layout. */
	runsPaneSize = $state(36)
	/** Whether the run panel lists its steps under the progress bar. */
	runStepsOpen = $state(false)
	runLogsCollapsed = $state(true)
	/** Which runs the runs column lists, kept across a remount of the layout. */
	runsFilter = $state<'all' | 'flow-test' | 'step-test' | 'deployed'>('all')
	/** Whether the user owns the flow of the run on screen, as approvals ask. */
	isOwner = $state(false)
	/** The approvals the run on screen waits for, keyed by the waiting job. */
	readonly suspendStatus: StateStore<Record<string, { job: Job; nb: number }>> = $state({
		val: {}
	})
	readonly waitingNested = $derived(
		this.job?.type === 'QueuedJob' && Object.keys(this.suspendStatus.val).length > 0
	)
	/** When each step of the run on screen started and how long it took, for a timeline. */
	durationStatuses = $state<Record<string, DurationStatus>>({})

	/** The run a step test closed, whose step states are still the steps' results. */
	#closedRun = $state.raw<Job>()
	/** The run the steps' results come from: the run on screen, else the run a step test closed. */
	readonly resultsRun = $derived(this.job ?? this.#closedRun)

	/**
	 * The steps the flow changed, renamed or gained since `resultsRun` started, against the flow
	 * that run used. Undefined when there is no such run or its flow is not loaded yet.
	 */
	editedSteps = $derived.by(() => {
		const run = this.resultsRun
		const ran = run?.raw_flow
		if (!run || !ran) return undefined
		const current = this.#deps.flowStore.val.value
		const end = this.testedThrough(run.id)
		const compared = end ? (throughStep(current, end)?.value ?? current) : current
		const { changed, renamed, added, reordered } = stepsEditedSinceRun(ran, compared)
		const settings = changedRunSettings(ran, compared)
		return {
			settings,
			changed: new Set(changed),
			renamed: new Set(renamed),
			added: new Set(added),
			reordered,
			stale: settings.length
				? new Set(collectAllFlowModuleIds(compared))
				: staleStepIds(compared, changed, reordered)
		}
	})

	changeSinceRun(id: string): string {
		const ran = this.resultsRun?.raw_flow
		if (!ran || !this.editedSteps?.changed.has(id)) return ''
		const before = findModuleInFlow(ran, id)
		const after = findModuleInFlow(this.#deps.flowStore.val.value, id)
		const detail = before && after ? describeStepChange(before, after) : ''
		return detail || (this.editedSteps.reordered.has(id) ? 'Step order changed' : '')
	}

	/** The step the run on screen was started at, when it continues an earlier run. */
	startedAtStep = $derived(restartOf(this.job)?.step_id)

	/** The run that the run on screen continues, when it was started at a step. */
	continuesRun = $derived(restartOf(this.job)?.flow_job_id)

	#sourceRun = resource(
		() => this.continuesRun && this.runId,
		async (runId, _previous, { signal }) => {
			const id = this.continuesRun
			const workspace = this.workspace
			if (!runId || !id || !workspace) return
			const parallelStep = restartOf(this.job)?.failed_only ? this.startedAtStep : undefined
			// Only the parallel restart on screen needs its source's job ids. Keep them out of history.
			const source = parallelStep
				? await JobService.getJob({ workspace, id, noLogs: true, noCode: true }).catch(
						() => undefined
					)
				: await listedRuns(this)
						.detail(workspace, id)
						.catch(() => undefined)
			if (signal.aborted) throw new DOMException('Superseded', 'AbortError')
			if (!source) return
			const jobs =
				'flow_status' in source
					? source.flow_status?.modules.find((step) => step.id === parallelStep)?.flow_jobs
					: undefined
			return { runId, label: runLabel(source), jobs }
		}
	)
	sourceRun = $derived(
		this.#sourceRun.current?.runId === this.runId ? this.#sourceRun.current : undefined
	)
	resumed = $derived(resumedStep(this.job, this.sourceRun?.jobs, this.moduleStates))

	iterationCount(id: string) {
		const flow = this.job?.raw_flow
		return iterationCount(flow && findModuleInFlow(flow, id), this.moduleStates[id])
	}

	keptSteps = $derived(keptStepIds(this.job, this.moduleStates, this.resumed))

	inputRevision = $state(0)
	showInputErrors = $state(false)
	pendingInputEdit = $state<() => 'field' | 'preview' | undefined>()
	inputSource = $state<Pick<Job, 'id' | 'started_at' | 'created_at'>>()
	/** What loading a run's inputs into the form changed in them, until the next run. */
	inputNotice = $state<{
		title: string
		changes: string[]
		loaded: Record<string, any>
		undo: () => void
	}>()
	/** The notice while the form still holds the values it is about: a changed field ends it. */
	get shownInputNotice() {
		const notice = this.inputNotice
		return notice && deepEqual(this.#deps.previewArgs.val, notice.loaded) ? notice : undefined
	}
	// Keep the intended endpoint while the form is open for review or to fix an input.
	testThrough = $state<string>()
	justTested = $state(false)
	hasInputs = $derived.by(
		() =>
			Object.keys(this.#deps.flowStore.val.schema?.properties ?? {}).length > 0 ||
			Object.keys(this.#deps.previewArgs.val ?? {}).length > 0
	)

	/** Whether the Input form holds the inputs of the run on screen. True without a run. */
	formMatchesRun = $derived.by(() => {
		const args = this.job?.args
		if (!args) return true
		return deepEqual(comparableInputs(args), comparableInputs(this.#deps.previewArgs.val))
	})

	// A job's path alone cannot identify a test of this draft. The form treats
	// omitted, null and empty values alike for display, but repeating needs an exact match.
	readonly sameTestInputs = $derived.by(() => {
		const job = this.job
		if (!job?.args) return false
		const schema = this.inputSchemas.get(job.id)
		if (schema && !deepEqual(schema, this.#deps.flowStore.val.schema)) return false
		const localTest =
			this.recordingMetadata.has(job.id) ||
			(job.type === 'CompletedJob' &&
				job.job_kind === 'flowpreview' &&
				!job.is_flow_step &&
				!this.startedAtStep &&
				!!schema)
		return localTest && deepEqual(withoutInternalArgs(job.args), this.#deps.previewArgs.val)
	})

	/** A run picked on screen whose inputs are not in the form: the run button runs it again, with
	 * its own inputs. */
	offersRerun = $derived(
		!!this.runId &&
			(!this.justTested || (!!this.startedAtStep && !this.formMatchesRun)) &&
			!this.sameTestInputs &&
			!(this.inputSource?.id === this.runId && this.formMatchesRun) &&
			(this.hasInputs || Object.keys(withoutInternalArgs(this.job?.args)).length > 0)
	)

	canRepeat = $derived(
		(this.justTested || this.sameTestInputs) &&
			this.formMatchesRun &&
			!this.startedAtStep &&
			this.testThrough === (this.runId && this.testedThrough(this.runId)) &&
			!this.editedSteps?.added.size &&
			!this.editedSteps?.settings.length &&
			!this.editedSteps?.changed.size
	)

	// Editing inputs returns the overview to the draft. Keep the last job available to
	// inspect and to supply results to individual steps. Explicitly choosing it in history
	// shows the run again even when its inputs differ from the draft. On the flow's page the
	// inputs are only the next run's, and a failed run stays in view while one is fixed.
	readonly draftInputsChanged = $derived.by(
		() =>
			!this.#deps.startRun &&
			this.justTested &&
			this.job?.type === 'CompletedJob' &&
			!this.startedAtStep &&
			!this.formMatchesRun
	)
	readonly visibleRunId = $derived(this.draftInputsChanged ? undefined : this.runId)
	readonly matchingBranch = $derived.by(() => {
		if (this.visibleRunId) return
		const { value, schema } = this.#deps.flowStore.val
		return draftBranchMatch(value, schema, this.#deps.previewArgs.val)
	})

	draftBranchHint(id: string, branch: number): string | undefined {
		const choice = this.matchingBranch
		if (choice?.id === id && choice.branch === branch) return `Would run · ${choice.reason}`
	}

	inputForm?: () => { element: HTMLElement | undefined; valid: boolean }
	/** The open step's Inputs tab, where a test of the step that cannot start says why. */
	stepInputs?: () => { step: string; element: HTMLElement | undefined }
	/** The step whose last test could not start for want of an input value. Its Inputs tab marks
	 * what stopped it until a test of the step starts. */
	blockedStep = $state<string>()
	readonly unfinishedConditions = new Set<() => void>()

	/** Brings into view the input that stopped a test of the open step. False when that step's
	 * Inputs tab is not on screen to show it. */
	showBlockedInput = async (step: string, input: string | undefined): Promise<boolean> => {
		this.blockedStep = step
		await tick()
		const inputs = this.stepInputs?.()
		const line =
			input && inputs?.step === step
				? inputs.element?.querySelector<HTMLElement>(`[data-input-value="${CSS.escape(input)}"]`)
				: undefined
		line?.scrollIntoView({ block: 'nearest' })
		return !!line
	}

	checkPendingEdits() {
		const input = this.pendingInputEdit?.()
		if (input) {
			sendUserToast(
				input === 'field'
					? 'Save or cancel the field first.'
					: 'Apply or discard the inputs first.',
				true
			)
			return false
		}
		const focus = this.unfinishedConditions.values().next().value
		if (!focus) return true
		focus()
		sendUserToast('Finish the condition or discard your change first.', true)
		return false
	}

	// The overview and Test flow use the same check. Looking at the overview must not edit the draft.
	#preparedInputs = $derived.by(() => {
		const { flowStore, previewArgs } = this.#deps
		const schema = $state.snapshot(flowStore.val.schema ?? {})
		const { args } = enforceDisabledDefaults($state.snapshot(previewArgs.val), schema)
		const problem = prepareFlowTestInputs(schema, args)
		if (problem !== 'pending') return { args, problem }
	})

	get inputProblem() {
		return this.#preparedInputs?.problem
	}

	prepareInputs = async () => {
		if (!this.#preparedInputs) await quickjsReady()
		const prepared = this.#preparedInputs
		if (!prepared) return { message: 'Could not check the flow inputs.' }
		if (prepared.problem) return prepared.problem
		const { previewArgs } = this.#deps
		if (!deepEqual(previewArgs.val, prepared.args)) previewArgs.val = prepared.args
	}

	#deps: FlowTestSessionDeps
	#starting = false
	#unfinishedOnScreen: string | undefined = undefined
	#historySelection = 0
	#iterationSelector: ((choice: IterationChoice) => void) | undefined = undefined

	constructor(deps: FlowTestSessionDeps) {
		this.#deps = deps
	}

	get workspace(): string | undefined {
		return this.#deps.workspace()
	}

	/**
	 * Whether a test shortcut pressed now is for this editor: not when focus is outside it, when a
	 * drawer or a modal is open over it, or when the key is typed where it means something else.
	 */
	acceptsKeys = (event: KeyboardEvent): boolean => this.#deps.acceptsKeys?.(event) ?? true

	/** Only the currently mounted step can accept a test from the graph. */
	testOpenStep?: (id: string) => boolean

	/** The inputs the run on screen started with, fetched when the job holds only a placeholder. */
	runInputs = async (): Promise<Record<string, any> | undefined> => {
		const job = this.job
		if (!job) return undefined
		let args: Record<string, any> | undefined = job.args
		if (args?.reason === 'WINDMILL_TOO_BIG') {
			args = (await JobService.getJobArgs({
				workspace: this.workspace ?? job.workspace_id ?? '',
				id: job.id
			})) as Record<string, any>
		}
		if (args?.reason === 'PREPROCESSOR_ARGS_ARE_DISCARDED' || args?.reason === 'WINDMILL_TOO_BIG') {
			sendUserToast('The inputs for this run are unavailable', true)
			return undefined
		}
		return withoutInternalArgs(args)
	}

	#clearStepResults() {
		for (const [id, test] of Object.entries(this.#deps.modulesTestStates.states)) {
			if (test.testJob && !test.loading) this.discardStepTest(id)
		}
	}

	/** Puts the inputs of the run on screen in the form. `rerun` does so only when they fit the flow
	 * as they are, for a run to start with them at once; inputs the flow changed since are loaded
	 * as `review` loads them, to be checked first. Resolves to the mode applied. */
	useRunInputs = async (
		mode: 'review' | 'copy' | 'rerun',
		stillViewing: () => boolean = () => true
	): Promise<'review' | 'copy' | 'rerun' | undefined> => {
		const selection = this.#historySelection
		const inputs = await this.runInputs()
		if (!this.job || !inputs || selection !== this.#historySelection || !stillViewing()) return
		const { flowStore, previewArgs } = this.#deps
		const schema = flowStore.val.schema as Schema | undefined
		const { args, undeclaredKeys, resetKeys, clearedKeys } = coerceArgsToSchema(inputs, schema)
		const notRun =
			mode === 'rerun' && undeclaredKeys.length + resetKeys.length + clearedKeys.length > 0
		if (notRun) mode = 'review'
		const previous = $state.snapshot(previewArgs.val)
		const previousSource = this.inputSource
		const { id, started_at, created_at } = this.job
		this.inputSource = { id, started_at, created_at }
		const loaded = withSchemaDefaults($state.snapshot(args), schema)
		previewArgs.val = $state.snapshot(loaded)
		this.inputNotice = undefined
		if (mode === 'rerun') {
			// The run it starts is the feedback, and replaces the run on screen.
			this.inputRevision++
			return mode
		}
		if (mode === 'review') {
			// From a run opened in Run history, back to editing with the results set aside.
			if (this.viewing) this.stopViewing()
			else this.selectRun(undefined)
		}
		const revision = ++this.inputRevision
		const undo = () => {
			if (
				revision !== this.inputRevision ||
				this.inputSource?.id !== id ||
				!deepEqual(loaded, previewArgs.val)
			)
				return
			previewArgs.val = previous
			this.inputSource = previousSource
			this.inputNotice = undefined
			this.inputRevision++
		}
		const changes = [
			undeclaredKeys.length &&
				`Skipped inputs missing from this flow: ${undeclaredKeys.join(', ')}`,
			clearedKeys.length && `Cleared incompatible inputs: ${clearedKeys.join(', ')}`,
			resetKeys.length && resetKeysToast(resetKeys)
		].filter((change): change is string => !!change)
		if (mode === 'review' && changes.length) {
			// The form opens on these inputs, so what loading them changed is said above it.
			this.inputNotice = {
				title: notRun
					? 'Not run: the flow’s inputs changed since this run'
					: 'Loaded this run’s inputs with changes',
				changes,
				loaded,
				undo
			}
			return mode
		}
		sendUserToast(changes.join('. ') || 'Loaded inputs from this run', changes.length > 0, [
			{ label: 'Undo', callback: undo }
		])
		return mode
	}

	watchLoop = (id: string, flowJobId: string, count: number, done: boolean) => {
		const loop = $state<LoopResult>({ flowJobId, count, status: done ? 'idle' : 'running' })
		this.#loops.set(id, loop)
		return () => {
			loop.request?.cancel()
			if (this.#loops.get(id) !== loop) return
			this.#loops.delete(id)
			const step = this.#deps.flowStateStore.val[id]
			if (step && !this.isTestedAlone(id)) delete step.previewResult
		}
	}

	async #loadLoop(id: string, loop: LoopResult) {
		const workspace = this.workspace
		if (!workspace) return
		loop.status = 'loading'
		try {
			loop.request = JobService.resultById({ workspace, flowJobId: loop.flowJobId, nodeId: id })
			const result = await loop.request
			if (this.#loops.get(id) !== loop || this.workspace !== workspace) return
			const step = this.#deps.flowStateStore.val[id]
			if (
				!step ||
				!Array.isArray(result) ||
				result.length !== loop.count ||
				result.some((item) => item === 'WINDMILL_TOO_BIG' || item?.reason === 'WINDMILL_TOO_BIG')
			) {
				loop.status = 'unavailable'
			} else if (JSON.stringify(result).length > 5 * 1024 * 1024) {
				loop.status = 'too-large'
			} else {
				if (!this.isTestedAlone(id)) step.previewResult = result
				loop.status = 'ready'
			}
		} catch {
			loop.status = 'unavailable'
		} finally {
			loop.request = undefined
		}
	}

	loopInputProblem(stepId: string, expr: string, load = false): string | undefined {
		let problem: string | undefined
		const all = () => getPreviousIds(stepId, this.#deps.flowStore.val, false)
		for (const id of resultReferences(expr, all)) {
			const loop = this.#loops.get(id)
			if (
				!loop ||
				this.isTestedAlone(id) ||
				findModuleInFlow(this.#deps.flowStore.val.value, id)?.mock?.enabled
			)
				continue
			if (load && loop.status === 'idle') void this.#loadLoop(id, loop)
			if (loop.status === 'ready') continue
			if (loop.status === 'running') problem = `Wait for loop ${id} to finish.`
			else if (loop.status === 'too-large')
				problem = `Loop ${id} returned too much data. Override this input to test the step.`
			else if (loop.status === 'unavailable')
				problem = `The full result of loop ${id} is unavailable. Override this input to test the step.`
			else problem = `Loading the full result of loop ${id}…`
		}
		return problem
	}

	prepareLoopInputs(
		mod: FlowModule,
		overridden: (name: string) => boolean
	): StepArgsProblem | undefined {
		if (!('input_transforms' in mod.value)) return
		let problem: StepArgsProblem | undefined
		for (const [name, transform] of Object.entries(mod.value.input_transforms ?? {})) {
			if (transform?.type !== 'javascript' || overridden(name)) continue
			const issue = this.loopInputProblem(mod.id, transform.expr ?? '', true)
			if (issue) problem ??= { message: `${name} — ${issue}`, input: name }
		}
		return problem
	}

	/** Shows another iteration of a loop of the run on screen, on the graph and in the panel. */
	selectIteration = (choice: IterationChoice): void => {
		this.#iterationSelector?.(choice)
	}

	/** For the host: how the viewer of the run on screen changes iteration. */
	setIterationSelector = (selector: ((choice: IterationChoice) => void) | undefined): void => {
		this.#iterationSelector = selector
	}

	/** For the host: the started run to follow to its end while another run is on screen. */
	get startedRunOffScreen(): string | undefined {
		return this.startedRunId !== this.runId ? this.startedRunId : undefined
	}

	testFlow = async (
		opts: TestFlowScope & { conversationId?: string } = {}
	): Promise<string | undefined> => {
		const { flowStore, previewArgs, pathStore, stepHistoryLoader } = this.#deps
		// `isRunning` rises only once the server answered: a second press in between starts nothing.
		if (this.#starting || (this.waitsForRun && !opts.conversationId)) return undefined
		if (!capabilitiesInWorkspace(this.workspace).run) {
			sendUserToast('Your role cannot run flows in this workspace.', true)
			return
		}
		this.#starting = true
		if (stepHistoryLoader.flowJobInitial !== false) {
			stepHistoryLoader.setFlowJobInitial(false)
		}
		let jobId: string
		try {
			const history = this.history
			const workspace = history.workspace
			const flow: ExtendedOpenFlow = $state.snapshot(flowStore.val)
			const path = get(pathStore) || this.#storagePath?.() || ''
			const source = opts.restartedFrom?.flow_job_id
			if (opts.restartedFrom && (!source || source !== this.job?.id || source !== this.runId))
				return
			// A restart inherits the source's status slots. Send the same boundary in the definition
			// too, including a partial loop or branch body.
			const through = opts.through ?? (source && this.testedThrough(source))
			if ('through' in opts || through !== undefined) {
				const scoped = through && throughStep(flow.value, through)
				if (!scoped) {
					sendUserToast(
						'Could not find a unique step to end this test. Select the step again.',
						true
					)
					return
				}
				flow.value = scoped.value
			}
			let args = previewArgs.val
			if (opts.restartedFrom) {
				if (!matchesRestartScope(this.job, flow.value.modules, opts.restartedFrom)) {
					sendUserToast(
						'The steps in this run no longer match the flow. Test the flow before restarting.',
						true
					)
					return
				}
				const original = await this.runInputs()
				if (!original || source !== this.job?.id) return
				args = coerceArgsToSchema($state.snapshot(original), flow.schema).args
				await quickjsReady()
				const problem = prepareFlowTestInputs(flow.schema ?? {}, args)
				// Reusing earlier results also means keeping their inputs, including omitted fields.
				if (problem || !deepEqual(args, original)) {
					sendUserToast(
						'This run’s inputs no longer match the flow. Review the inputs and test the flow.',
						true
					)
					return
				}
			}
			args = await processSecretArgs(args, flow.schema as Schema | undefined, workspace)
			if (source && (source !== this.job?.id || source !== this.runId)) return
			const schema = flow.schema
			const steps: Record<string, InputSchema> = {}
			for (const [id, step] of Object.entries(this.#deps.flowStateStore.val)) {
				if (step?.schema) steps[id] = $state.snapshot(step.schema)
			}
			const { startRun } = this.#deps
			jobId = startRun
				? await startRun(args)
				: await runFlowPreview(
						args,
						flow,
						path,
						opts.restartedFrom,
						opts.conversationId,
						undefined,
						workspace,
						previewOnBehalfOf(this.#deps.actingUser(), flow.on_behalf_of, flow.on_behalf_of_email)
					)
			if (!startRun)
				history.record(jobId, { through, schemaRevision: await schemaRevision(schema) })
			if (history !== this.history) return
			if (schema) this.inputSchemas.set(jobId, schema)
			this.recordingMetadata.set(jobId, { path, summary: flow.summary })
			this.stepSchemas.set(jobId, steps)
		} catch (e) {
			// The chat follows the turn its conversation is still answering rather than
			// reporting a failed run, so the refusal goes back to it.
			if (opts.conversationId && e instanceof ApiError && e.status === 409) throw e
			sendUserToast('Could not test the flow', true, undefined, apiErrorMessage(e))
			return undefined
		} finally {
			this.#starting = false
		}
		this.selectRun(jobId)
		this.justTested = true
		this.inputSource = undefined
		this.inputNotice = undefined
		this.startedRunId = jobId
		this.cancelling = false
		this.runsVersion++
		this.#deps.onTestJob?.({ jobId })
		return jobId
	}

	cancel = async (): Promise<void> => {
		const id = this.startedRunId
		if (!id || id !== this.runId || this.cancelling) return
		this.cancelling = true
		try {
			await JobService.cancelQueuedJob({ workspace: this.workspace ?? '', id, requestBody: {} })
		} catch (e) {
			if (id !== this.startedRunId) return
			this.cancelling = false
			sendUserToast('Could not cancel this test', true, undefined, apiErrorMessage(e))
		}
	}

	selectRun = (id: string | undefined): void => {
		this.#historySelection++
		this.openIteration = undefined
		this.justTested = false
		// Whatever the editor shows next replaces the results set aside for a viewed run.
		this.viewing = undefined
		this.#setAside = undefined
		if (id) {
			// Even reselecting the same run must restore its steps' results, including the
			// values downstream step tests read. Overrides on their inputs are separate.
			this.#clearStepResults()
		}
		if (id !== this.runId) this.#show(id)
	}

	/**
	 * A flow run opened from Run history, shown read-only as it ran. The editor's own results are
	 * set aside meanwhile, and leaving the run puts them back.
	 */
	viewing = $state<string | undefined>(undefined)
	#setAside: SetAsideResults | undefined

	viewRun = (id: string): void => {
		this.#setAside ??= this.#takeResults()
		this.viewing = id
		this.#historySelection++
		this.openIteration = undefined
		this.justTested = false
		if (id !== this.runId) this.#show(id)
	}

	stopViewing = (): void => {
		const aside = this.#setAside
		this.viewing = undefined
		this.#setAside = undefined
		if (!aside) return
		this.#historySelection++
		this.openIteration = undefined
		this.justTested = aside.justTested
		// The viewer of that run is still mounted and holds its states.
		if (aside.runId && aside.runId === this.runId) return
		this.#show(aside.runId)
		this.#closedRun = aside.closedRun
		// A run's viewer reloads these when it mounts, but a step test may close the run first.
		this.job = aside.job
		this.moduleStates = aside.moduleStates
		this.durationStatuses = aside.durationStatuses
		for (const [id, loop] of aside.loops) this.#loops.set(id, loop)
		for (const [id, slot] of Object.entries(this.#deps.flowStateStore.val)) {
			const saved = aside.slots.get(id)
			if (slot && saved && !this.isTestedAlone(id)) Object.assign(slot, saved)
		}
	}

	#takeResults(): SetAsideResults {
		const slots = new Map<string, StepPreview>()
		for (const [id, slot] of Object.entries(this.#deps.flowStateStore.val)) {
			if (!slot || this.isTestedAlone(id)) continue
			const { previewResult, previewArgs, previewJobId, previewSuccess, previewLogs } = slot
			slots.set(id, { previewResult, previewArgs, previewJobId, previewSuccess, previewLogs })
		}
		return {
			runId: this.runId,
			job: this.job,
			closedRun: this.#closedRun,
			justTested: this.justTested,
			moduleStates: this.moduleStates,
			durationStatuses: this.durationStatuses,
			loops: this.#detachedLoops(),
			slots
		}
	}

	/** Copies of the loops' results that the cleanup of the viewer that registered them leaves
	 * alone: it cancels a pending load, so a copy of one still loading starts over. */
	#detachedLoops(): Map<string, LoopResult> {
		const copies = new Map<string, LoopResult>()
		for (const [id, loop] of this.#loops) {
			const copy = $state<LoopResult>({
				flowJobId: loop.flowJobId,
				count: loop.count,
				status: loop.status === 'loading' ? 'idle' : loop.status
			})
			copies.set(id, copy)
		}
		return copies
	}

	/** The step whose result a click just opened, for its panel to draw the eye to the result once. */
	resultPulse = $state<{ id: string; count: number }>()

	/** Opens the step's panel on its result. */
	openRunStep(id: string, selection: SelectionManager) {
		const ran = this.viewing ? this.job?.raw_flow : undefined
		if (
			!findModuleInFlow(this.#deps.flowStore.val.value, id) &&
			!(ran && findModuleInFlow(ran, id))
		)
			return
		selection.selectId(id, { openPanel: true })
		this.tab = 'result'
		this.resultPulse = { id, count: (this.resultPulse?.count ?? 0) + 1 }
	}

	/** The step's test, when its panel shows it as the step's result. */
	visibleStepTest(stepId: string) {
		const test = this.#deps.modulesTestStates.states[stepId]
		return this.tab === 'result' && (test?.loading || test?.testJob) ? test : undefined
	}

	/**
	 * Makes an earlier test of a step alone the step's result again, as if it had just finished:
	 * it closes the run on screen as a new test would, its panel shows it, and later steps tested
	 * alone read its result. A test still running keeps its place.
	 */
	openStepTest = async (stepId: string, jobId: string): Promise<void> => {
		const selection = ++this.#historySelection
		this.openIteration = undefined
		const history = this.history
		const workspace = history.workspace
		if (!workspace) return
		const states = this.#deps.modulesTestStates.states
		if (states[stepId]?.loading) {
			this.tab = 'result'
			return
		}
		const previous = states[stepId]?.testJob
		let job: Job
		try {
			job = await JobService.getJob({ workspace, id: jobId, noCode: true })
		} catch (e) {
			if (selection === this.#historySelection) {
				sendUserToast('Could not load the test', true, undefined, apiErrorMessage(e))
			}
			return
		}
		// A late response would also overwrite the result that downstream steps read.
		if (
			history !== this.history ||
			selection !== this.#historySelection ||
			states[stepId]?.testJob !== previous
		)
			return
		if (job.type !== 'CompletedJob') {
			sendUserToast('This step test is still running. Reopen it from run history once it finishes.')
			return
		}
		const target = history.test(jobId)
		if (
			!matchesStepTest(
				findModuleInFlow(this.#deps.flowStore.val.value, stepId),
				job,
				target?.step === stepId ? target.subflow : undefined
			)
		) {
			sendUserToast(
				'This test belongs to a different step. Test the current step to use its result.'
			)
			return
		}
		const test = (states[stepId] ??= { loading: false })
		if (test.loading) return
		this.stopViewing()
		this.closeRun()
		if (job.canceled && this.isTestedAlone(stepId)) this.discardStepTest(stepId)
		this.tab = 'result'
		test.testJob = job
		const slot = this.#deps.flowStateStore.val[stepId]
		if (slot && !job.canceled) {
			slot.previewResult = job.result
			slot.previewSuccess = job.success
			slot.previewJobId = job.id
			slot.previewLogs = job.logs
		}
	}

	/**
	 * A step test starting closes the finished run on screen: its step states stay on the graph,
	 * and in `flowStateStore`, as the steps' results. A run still going stays on screen.
	 */
	closeRun = (): void => {
		const job = this.job
		if (!this.runId || job?.type !== 'CompletedJob') return
		this.#historySelection++
		this.#closedRun = job
		// The viewer's cleanup drops a loop's full result unless its entry was replaced: a later
		// step test may still read the result, and load it from the run.
		for (const [id, loop] of this.#detachedLoops()) this.#loops.set(id, loop)
		this.runId = undefined
		this.job = undefined
		this.justTested = false
		this.openIteration = undefined
		this.suspendStatus.val = {}
	}

	/** Whether the step was edited since the result it shows: its test's, else the run's. */
	editedSinceResult(step: FlowModule): boolean {
		// A viewed run is drawn with the steps it ran: the edits since are marked on its graph.
		if (this.viewing) return false
		const test = this.#deps.modulesTestStates.states[step.id]
		if (test?.loading) return false
		if (test?.testJob) return this.stepChangedSinceTest(step, test.testJob.id)
		return !!this.editedSteps?.changed.has(step.id)
	}

	/** Only a test with an outcome of its own keeps the step's `flowStateStore` slot. */
	isTestedAlone = (stepId: string): boolean => {
		const job = this.#deps.modulesTestStates.states[stepId]?.testJob
		return job?.type === 'CompletedJob' && !job.canceled
	}

	/** Drops the step's own test and gives its `flowStateStore` slot back to the run on screen. */
	discardStepTest = (stepId: string): void => {
		const test = this.#deps.modulesTestStates.states[stepId]
		if (test) test.testJob = undefined
		const slot = this.#deps.flowStateStore.val[stepId]
		if (!slot) return
		const ran = this.moduleStates[stepId]
		if (ran?.job_id) {
			// A loop's slot holds the results of its iterations, as the viewer writes it.
			slot.previewResult = ran.flow_jobs_results ?? ran.result
			slot.previewArgs = ran.args
			slot.previewJobId = ran.job_id
			slot.previewSuccess =
				ran.type === 'Success' ? true : ran.type === 'Failure' ? false : undefined
			slot.previewLogs = ran.logs
		} else {
			clearStepPreview(slot)
		}
	}

	/** For the host: the viewer loaded or refreshed the run on screen. */
	runLoaded = (job: Job): void => {
		if (job.type === 'QueuedJob') this.#unfinishedOnScreen = job.id
	}

	/** For the host: the viewer holds a finished run, which may have been finished before it
	 * was put on screen. */
	runDone = (done: CompletedJob): void => {
		const endedOnScreen = done.id === this.#unfinishedOnScreen
		if (endedOnScreen) this.#unfinishedOnScreen = undefined
		if (!this.startedRunDone(done.id) && endedOnScreen) this.runsVersion++
		this.#deps.executionCount.update((count) => count + 1)
		for (const mod of done.flow_status?.modules ?? []) {
			this.#deps.stepHistoryLoader.resetInitial(mod.id)
		}
	}

	/** For the host: a run has finished. Returns whether it was the started run, still open. */
	startedRunDone = (id: string): boolean => {
		if (id !== this.startedRunId) return false
		this.startedRunId = undefined
		this.cancelling = false
		this.runsVersion++
		return true
	}

	async restoreInputSchemas(ids: string[]) {
		const history = this.history
		const pending = ids.filter((id) => !this.inputSchemas.has(id) && history.flowSchemaRevision(id))
		if (!pending.length) return
		// A later draft may reuse a key for a different unit or a password. Only an exact match
		// can supply display names and masking rules for a past test.
		const schema = $state.snapshot(this.#deps.flowStore.val.schema)
		if (!schema) return
		const revision = await schemaRevision(schema)
		if (!revision || history !== this.history) return
		for (const id of pending) {
			if (history.flowSchemaRevision(id) === revision) this.inputSchemas.set(id, schema)
		}
	}

	// `moduleStates` is emptied before the viewer sees the new id: on a change of id it deletes
	// the `flowStateStore` entry, schema included, of every step still listed there.
	#show(id: string | undefined) {
		this.#loops.clear()
		this.#closedRun = undefined
		// A step skipped in the next run never writes its slot, which later step tests read.
		for (const stepId of Object.keys(this.#deps.flowStateStore.val)) {
			if (!this.isTestedAlone(stepId)) clearStepPreview(this.#deps.flowStateStore.val[stepId])
		}
		this.runId = id
		if (id) void this.restoreInputSchemas([id])
		this.job = undefined
		this.moduleStates = {}
		this.durationStatuses = {}
		this.suspendStatus.val = {}
	}
}

export function setFlowTestSession(session: FlowTestSession | undefined): void {
	setContext(FLOW_TEST_SESSION_KEY, session)
}

/** Undefined outside a flow editor: run viewers, the dev pages and the agent editor mount the
 * same panels and graph nodes without one. */
export function getFlowTestSession(): FlowTestSession | undefined {
	return getContext<FlowTestSession | undefined>(FLOW_TEST_SESSION_KEY)
}
