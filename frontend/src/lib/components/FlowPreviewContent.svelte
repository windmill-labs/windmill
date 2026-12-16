<script lang="ts">
	import HostWindow from '$lib/components/common/HostWindow.svelte'
	import {
		ApiError,
		type Job,
		JobService,
		type RestartedFrom,
		type FlowModule,
		type OpenFlow,
		type ScriptLang
	} from '$lib/gen'
	import { Badge, Button } from './common'
	import { createEventDispatcher, getContext, tick, untrack } from 'svelte'
	import type { FlowEditorContext } from './flows/types'
	import { runFlowPreview } from './flows/utils.svelte'
	import { processSecretArgs } from './secretArgUtils'
	import SchemaForm from './SchemaForm.svelte'
	import SchemaFormWithArgPicker from './SchemaFormWithArgPicker.svelte'
	import FlowStatusViewer from '../components/FlowStatusViewer.svelte'
	import FlowProgressBar from './flows/FlowProgressBar.svelte'
	import FlowExecutionStatus from './runs/FlowExecutionStatus.svelte'
	import JobDetailHeader from './runs/JobDetailHeader.svelte'
	import {
		AlertTriangle,
		Info,
		Circle,
		CornerDownLeft,
		Download,
		ExternalLink,
		Loader2,
		Lock,
		Pencil,
		Play,
		Plus,
		RefreshCw,
		X
	} from 'lucide-svelte'
	import { Pane, Splitpanes } from 'svelte-splitpanes'
	import FlowGraphV2 from './graph/FlowGraphV2.svelte'
	import { SelectionManager } from './graph/selectionUtils.svelte'
	import { setFlowRunEditedSteps, stepsEditedSinceRun } from './graph/flowRunEditedSteps'
	import {
		apiErrorMessage,
		DynamicInput,
		sendUserToast,
		truncateRev,
		type StateStore
	} from '$lib/utils'
	import JobStatus from './JobStatus.svelte'
	import TimeAgo from './TimeAgo.svelte'
	import { dfs } from './flows/dfs'
	import { sliceModules } from './flows/flowStateUtils.svelte'
	import InputSelectedBadge from './schema/InputSelectedBadge.svelte'
	import Toggle from './Toggle.svelte'
	import JsonInputs from './JsonInputs.svelte'
	import { argsToJsonPayload } from '$lib/schema'
	import type { Schema } from '$lib/common'
	import FlowHistoryJobPicker from './FlowHistoryJobPicker.svelte'
	import FlowTestRunPicker from './flows/header/FlowTestRunPicker.svelte'
	import type { DurationStatus, GraphModuleState } from './graph'
	import { getStepHistoryLoaderContext } from './stepHistoryLoader.svelte'
	import FlowChat from './flows/conversations/FlowChat.svelte'
	import { stateSnapshot } from '$lib/svelte5Utils.svelte'
	import FlowRestartButton from './FlowRestartButton.svelte'
	import { useNestedRestartState } from './useNestedRestartState.svelte'
	import { buildFlowRecording, downloadRecordingJson } from './recording/runRecording'
	import {
		useOperatingUser,
		useOperatingWorkspace
	} from '$lib/components/operatingWorkspace.svelte'
	import { previewOnBehalfOf } from '$lib/utils/previewOnBehalfOf'
	import { useRoleCapabilities } from '$lib/operatorWriteRights'

	const operatingWorkspace = useOperatingWorkspace()
	const operatingUser = useOperatingUser()
	const roleCaps = useRoleCapabilities()

	interface Props {
		previewMode: 'upTo' | 'whole'
		open: boolean
		preventEscape?: boolean
		jobId?: string | undefined
		job?: Job | undefined
		initial?: boolean
		selectedJobStep?: string | undefined
		selectedJobStepIsTopLevel?: boolean | undefined
		selectedJobStepType?: 'single' | 'forloop' | 'branchall' | 'parallel'
		rightColumnSelect?: 'timeline' | 'node_status' | 'node_definition' | 'user_states'
		branchOrIterationN?: number
		scrollTop?: number
		localModuleStates?: Record<string, GraphModuleState>
		localDurationStatuses?: Record<string, DurationStatus>
		onRunPreview?: (jobId?: string) => void
		render?: boolean
		onJobDone?: () => void
		upToId?: string | undefined
		customUi?: {
			tagLabel?: string | undefined
		}
		suspendStatus: StateStore<Record<string, { job: Job; nb: number }>>
		/** `page` lays the test out in place of the editor: a bar, then the graph beside the
		 * inputs form or the run. `drawer` stacks the form over the run. */
		layout?: 'drawer' | 'page'
		/** Page layout: leaves the test for the editor. */
		onEdit?: () => void
		/** Page layout: leaves the test for the editor, on the given step. */
		onEditStep?: (id: string) => void
		/** Page layout: shows what the flow changed since a run of it. */
		onShowChanges?: (ran: OpenFlow, current: OpenFlow) => void
		/** Page layout: runs the flow up to the given step, with the inputs as they are. */
		onRunUpTo?: (id: string) => void
	}

	let {
		previewMode = $bindable(),
		open,
		preventEscape = $bindable(false),
		jobId = $bindable(undefined),
		job = $bindable(undefined),
		initial = $bindable(false),
		selectedJobStep = $bindable(undefined),
		selectedJobStepIsTopLevel = $bindable(undefined),
		selectedJobStepType = $bindable('single'),
		rightColumnSelect = $bindable('timeline'),
		branchOrIterationN = $bindable(0),
		scrollTop = $bindable(0),
		localModuleStates = $bindable({}),
		localDurationStatuses = $bindable({}),
		onRunPreview,
		render = false,
		onJobDone,
		upToId = undefined,
		suspendStatus,
		layout = 'drawer',
		onEdit,
		onEditStep,
		onShowChanges,
		onRunUpTo
	}: Props = $props()

	let previewExpandedSubflows: Record<
		string,
		{ modules: import('$lib/gen').FlowModule[]; groups?: any[] }
	> = $state({})
	const restart = useNestedRestartState({
		selectedJobStep: () => selectedJobStep,
		job: () => job,
		graphModuleStates: () => localModuleStates,
		expandedSubflows: () => previewExpandedSubflows
	})
	// `selectedJobStepType` and `selectedJobStepIsTopLevel` are still exposed as
	// `$bindable` props to legacy parents (FlowPreviewButtons binds them but
	// doesn't read them). Sync them out of the composable here so the prop
	// surface stays unchanged.
	$effect(() => {
		selectedJobStepIsTopLevel = restart.selectedJobStepIsTopLevel
	})
	$effect(() => {
		selectedJobStepType = restart.selectedJobStepType
	})
	let isRunning: boolean = $state(false)
	let jsonView: boolean = $state(false)
	let jsonEditor: JsonInputs | undefined = $state(undefined)
	let schemaHeight = $state(0)
	let isValid: boolean = $state(true)
	let isOwner: boolean = $state(false)

	export async function test(conversationId?: string): Promise<string | undefined> {
		renderCount++
		return await runPreview(previewArgs.val, undefined, conversationId)
	}

	const {
		selectionManager,
		previewArgs,
		flowStateStore,
		flowStore,
		pathStore,
		initialPathStore,
		fakeInitialPath,
		customUi,
		executionCount,
		devTempScriptRefs,
		opWorkspace
	} = $state(getContext<FlowEditorContext>('FlowEditorContext'))
	// Acting workspace when previewing inside an AI session; else the nav workspace.
	let opWs = $derived(opWorkspace?.() ?? $operatingWorkspace)
	const dispatch = createEventDispatcher()

	let renderCount: number = $state(0)
	let schemaFormWithArgPicker: SchemaFormWithArgPicker | undefined = $state(undefined)

	// Page layout: the inputs form stands in for the run until one starts, and again on "New run".
	let composing = $state(true)
	let chatMode = $derived(Boolean(flowStore.val.value?.chat_input_enabled))
	let showRun = $derived(jobId !== undefined && (!composing || chatMode))
	let formFields: HTMLDivElement | undefined = $state(undefined)
	let flowStatusViewer: FlowStatusViewer | undefined = $state(undefined)
	// A first press on Run with an input missing or invalid points at it; a second press with
	// the same inputs runs anyway. Held as the inputs warned about, so any edit withdraws it.
	let warnedArgs: string | undefined = $state(undefined)
	const argsKey = () => JSON.stringify(previewArgs.val ?? {})
	let invalidWarned = $derived(!isValid && warnedArgs !== undefined && warnedArgs === argsKey())
	// The run on screen was picked from the history rather than started here.
	let pickedFromHistory = $state(false)
	// The last run started from this editor, which leaving a history run returns to.
	let sessionJobId: string | undefined = $state(undefined)
	let sessionOutcome: 'success' | 'failure' | undefined = $state(undefined)
	// The runs started here up to a step, by job id: each holds only the steps before that one.
	let partialRuns: Record<string, string> = $state({})
	const composeSelection = new SelectionManager()
	let composeGraphHeight = $state(0)

	/** Steps of the run on screen that the flow in the editor has since changed, dropped or gained. */
	let editedSinceRun = $derived.by(() => {
		if (layout !== 'page' || !render || !showRun || isRunning || !job?.raw_flow) return undefined
		const edits = stepsEditedSinceRun(job.raw_flow, flowStore.val.value)
		// A run up to a step holds only the steps before it: the later ones were not added since.
		const added = partialRuns[job.id] ? [] : edits.added
		if (edits.changed.length + edits.renamed.length + added.length === 0) return undefined
		return { changed: edits.changed, renamed: edits.renamed, added }
	})
	// A rename leaves what the run showed standing: it is told, without the warning.
	const behaviourEditedSinceRun = $derived(
		!!editedSinceRun && editedSinceRun.changed.length + editedSinceRun.added.length > 0
	)
	const editedStepIds = $derived(new Set(editedSinceRun?.changed ?? []))
	setFlowRunEditedSteps(() => (layout === 'page' ? editedStepIds : undefined))

	let editedNotice = $derived.by(() => {
		if (!editedSinceRun) return ''
		const { changed, renamed, added } = editedSinceRun
		// One step goes by its name in the flow now, or in the run for a step dropped since.
		const nameIn = (modules: FlowModule[] | undefined, id: string) =>
			dfs(modules ?? [], (m) => m).find((m) => m.id === id)?.summary
		const steps = (ids: string[]) => {
			if (ids.length !== 1) return `${ids.length} steps`
			const summary =
				nameIn(flowStore.val.value.modules, ids[0]) || nameIn(job?.raw_flow?.modules, ids[0])
			return summary ? `${summary} (${ids[0]})` : `step ${ids[0]}`
		}
		const parts: string[] = []
		if (changed.length > 0) parts.push(`${steps(changed)} edited`)
		if (renamed.length > 0) parts.push(`${steps(renamed)} renamed`)
		// A past run may have been one up to a step, whose later steps were never added.
		if (added.length > 0 && !pickedFromHistory) parts.push(`${steps(added)} added`)
		let text = parts.length > 0 ? parts.join(', ') + ' since this run' : ''
		if (added.length > 0 && pickedFromHistory) {
			text += `${text ? '; ' : ''}${steps(added)} not in this run`
		}
		return text.charAt(0).toUpperCase() + text.slice(1)
	})

	// What the editor rewrites on its own when it reloads a step: it drops the step's lock and
	// its empty list of assets. Neither is an edit.
	const withoutEditorRewrites = (key: string, value: unknown) =>
		key === 'lock' || (key === 'assets' && Array.isArray(value) && value.length === 0)
			? undefined
			: value

	/** Page layout: hands the run on screen and the flow as it is now to the editor's diff. */
	function showChanges() {
		if (!job?.raw_flow) return
		const partialStep = partialRuns[job.id]
		const current = partialStep ? extractFlow('upTo', partialStep) : flowStore.val
		const clean = (flow: OpenFlow): OpenFlow =>
			JSON.parse(JSON.stringify(flow, withoutEditorRewrites))
		onShowChanges?.(clean({ ...current, value: job.raw_flow }), clean(current))
	}

	// A press that edits the flow in the editor's graph does nothing in Test mode: the note
	// that says so lights up.
	let readOnlyNudged = $state(false)
	let nudgeTimer: ReturnType<typeof setTimeout> | undefined = undefined
	function nudgeReadOnly() {
		readOnlyNudged = true
		clearTimeout(nudgeTimer)
		nudgeTimer = setTimeout(() => (readOnlyNudged = false), 2500)
	}
	function nudgeOnGraphPress(e: MouseEvent) {
		if (e.target instanceof Element && e.target.closest('.svelte-flow')) nudgeReadOnly()
	}
	let sidePaneOpen = $derived(chatMode || !showRun)
	let bodyWidth = $state(0)
	// A window too narrow to hold the form beside the graph has it under the graph.
	let stacked = $derived(bodyWidth > 0 && bodyWidth < 640)
	// A third of a wide window, but never so thin that the form's fields are cut.
	let sidePaneSize = $derived(
		stacked
			? 68
			: bodyWidth > 0
				? Math.min(55, Math.max(34, Math.round((420 / bodyWidth) * 100)))
				: 34
	)

	let editableSelectedStep = $derived.by(() => {
		const id = selectedJobStep
		if (!id || !showRun) return undefined
		return dfs(flowStore.val.value.modules ?? [], (m) => m.id).includes(id) ? id : undefined
	})

	function focusInputsNow() {
		formFields
			?.querySelector<HTMLElement>(
				'input:not([type="hidden"]):not([disabled]), textarea:not([disabled])'
			)
			?.focus()
	}

	/** Page layout: puts the cursor in the first input of the form, if the form is on screen. */
	export async function focusInputs() {
		await tick()
		focusInputsNow()
		// A menu that asked for the run hands the focus back to its trigger as it closes.
		setTimeout(() => {
			if (render && !showRun && !formFields?.contains(document.activeElement)) focusInputsNow()
		}, 150)
	}

	/** Page layout: shows the inputs form, prefilled from the run on screen when it came from history. */
	export async function newRun() {
		await usePastRunInputs()
		composing = true
		warnedArgs = undefined
		await focusInputs()
	}

	/** Page layout: a run that came from the history hands its inputs to the form. */
	async function usePastRunInputs() {
		if (!pickedFromHistory || !jobId) return
		const picked = jobId
		// The viewer loads the picked run on its own time, which a quick press can beat.
		const args =
			job?.id === picked
				? job.args
				: await JobService.getJobArgs({ workspace: opWs ?? '', id: picked }).catch(() => undefined)
		if (args && typeof args === 'object' && jobId === picked) {
			if (inputSelected !== 'history') savedArgs = $state.snapshot(previewArgs.val)
			await selectInput(args, 'history')
		}
	}

	export function isPastRunOnScreen() {
		return pickedFromHistory
	}

	export function isComposing() {
		return composing
	}

	/** Page layout: back from a run picked in the history to the last run started here, or the form. */
	function leavePastRun() {
		jobId = sessionJobId
		pickedFromHistory = false
		selectedJobStep = undefined
		// The form may hold the inputs of the run being left: it takes back its own.
		if (inputSelected === 'history') selectInput(undefined)
		if (!sessionJobId) composing = true
	}

	/** Page layout: shows a run picked in the history. */
	function showRunFromHistory(id: string) {
		composing = false
		if (id === jobId) return
		if (id === sessionJobId) return leavePastRun()
		jobId = id
		pickedFromHistory = true
		selectedJobStep = undefined
	}

	// The run on screen stopped at a step, which running it again does too.
	let partialRunStep = $derived.by(() => (job ? partialRuns[job.id] : undefined))

	async function runAgain() {
		if (partialRunStep && onRunUpTo) return runUpTo(partialRunStep)
		await runWholeFlow()
	}

	async function runWholeFlow() {
		await usePastRunInputs()
		previewMode = 'whole'
		recordingMode ? recordAndTest() : runPreview(previewArgs.val, undefined)
	}

	async function runUpTo(id: string) {
		await usePastRunInputs()
		onRunUpTo?.(id)
	}

	let bar: HTMLDivElement | undefined = $state(undefined)
	// The control that started a run leaves the screen with it, and the focus would fall to the
	// page: the bar takes it, so that the next Tab reaches the run's own controls.
	async function keepFocusInBar() {
		await tick()
		if (document.activeElement === document.body) bar?.focus()
	}

	/** Page layout: runs with the inputs as they are, or shows the form when a required one is empty. */
	export async function runOrCompose(): Promise<string | undefined> {
		if (chatMode) return undefined
		const required = (flowStore.val.schema as Schema | undefined)?.required ?? []
		const missing = required.some((key) => {
			const value = previewArgs.val?.[key]
			return value === undefined || value === null || value === ''
		})
		if (missing) {
			composing = true
			warnedArgs = argsKey()
			await focusInputs()
			return undefined
		}
		return await test()
	}

	function runFromForm() {
		if (!isValid && !invalidWarned && !jsonView) {
			warnedArgs = argsKey()
			const invalid = formFields?.querySelector<HTMLElement>(
				'input:invalid, textarea:invalid, [aria-invalid="true"]'
			)
			if (invalid) invalid.focus()
			else focusInputsNow()
			return
		}
		recordingMode ? recordAndTest() : runPreview(previewArgs.val, undefined)
	}

	/** How the last run started here went, whichever run is on screen. */
	export function getRunState(): 'running' | 'success' | 'failure' | undefined {
		if (isRunning) return 'running'
		return chatMode ? undefined : sessionOutcome
	}

	function onRunDone(completedJob: Job) {
		canceling = false
		// The button that had the focus, Cancel run for one, leaves with the run.
		if (layout === 'page' && open) keepFocusInBar()
		const canceled = 'canceled' in completedJob && completedJob.canceled
		const failed = 'success' in completedJob && !completedJob.success
		if (completedJob.id === sessionJobId) {
			// A run the user stopped neither passed nor failed.
			sessionOutcome = canceled ? undefined : failed ? 'failure' : 'success'
		}
		if (layout !== 'page' || selectedJobStep !== undefined || canceled) return
		const failedStep = failed
			? completedJob.flow_status?.modules?.find((m) => m.type === 'Failure' && m.id)?.id
			: undefined
		flowStatusViewer?.selectStep(failedStep ?? 'Result')
	}
	let currentJobId: string | undefined = $state(undefined)
	let stepHistoryLoader = getStepHistoryLoaderContext()
	let flowProgressBar: FlowProgressBar | undefined = $state(undefined)

	// Recording: nothing is captured live — once the run completes, its id is
	// remembered and the recording is built from the completed jobs on download.
	let lastRecordingJobId: string | undefined = $state(undefined)
	let recordedFlow: OpenFlow | undefined = undefined
	let downloadingRecording: boolean = $state(false)
	let recordingMode: boolean = $state(false)

	export function setRecordingMode(on: boolean) {
		recordingMode = on
	}

	let loadingHistory = $state(false)

	function extractFlow(
		previewMode: 'upTo' | 'whole',
		upTo: string | undefined = upToId ?? selectionManager.getSelectedId()
	): OpenFlow {
		if (previewMode === 'whole') {
			return flowStore.val
		} else {
			const flow = stateSnapshot(flowStore).val as OpenFlow
			const idOrders = dfs(flow.value.modules, (x) => x.id)
			let upToIndex = idOrders.indexOf(upTo ?? '')

			if (upToIndex != -1) {
				flow.value.modules = sliceModules(flow.value.modules, upToIndex, idOrders)
			}
			return flow
		}
	}

	let lastPreviewFlow: undefined | string = $state(undefined)
	export async function runPreview(
		args: Record<string, any>,
		restartedFrom: RestartedFrom | undefined,
		conversationId?: string | undefined
	) {
		let newJobId: string | undefined = undefined
		if (stepHistoryLoader?.flowJobInitial !== false) {
			stepHistoryLoader?.setFlowJobInitial(false)
		}
		try {
			lastPreviewFlow = flowSnapshot()
			flowProgressBar?.reset()
			const newFlow = extractFlow(previewMode)
			if (recordingMode) {
				// Any completed run in recording mode becomes downloadable, so pair
				// the flow as it is for *this* run — not a stale earlier capture.
				// Deep-cloned: extractFlow('whole') returns the live store object,
				// and edits made before download must not rewrite the run's definition.
				recordedFlow = JSON.parse(JSON.stringify(newFlow))
			}
			args = await processSecretArgs(args, flowStore.val.schema as any, opWs)
			newJobId = await runFlowPreview(
				args,
				newFlow,
				$pathStore,
				restartedFrom,
				conversationId,
				devTempScriptRefs?.(),
				opWorkspace?.(),
				previewOnBehalfOf(
					operatingUser.current,
					flowStore.val.on_behalf_of,
					flowStore.val.on_behalf_of_email
				)
			)
			jobId = newJobId
			isRunning = true
			composing = false
			warnedArgs = undefined
			pickedFromHistory = false
			sessionJobId = newJobId
			sessionOutcome = undefined
			const upToStep = upToId ?? selectionManager.getSelectedId()
			if (previewMode === 'upTo' && newJobId && upToStep) partialRuns[newJobId] = upToStep
			canceling = false
			if (layout === 'page') {
				selectedJobStep = undefined
				// Nothing is selected yet, so the timeline is what there is to watch.
				rightColumnSelect = 'timeline'
				keepFocusInBar()
			}
			if (inputSelected) {
				savedArgs = $state.snapshot(previewArgs.val)
				inputSelected = undefined
			}
			onRunPreview?.(newJobId)
		} catch (e) {
			isRunning = false
			jobId = undefined
			// The chat follows the turn its conversation is still answering rather than
			// reporting a failed run, so the refusal goes back to it.
			if (conversationId && e instanceof ApiError && e.status === 409) throw e
			sendUserToast('Could not run preview', true, undefined, apiErrorMessage(e))
		}
		schemaFormWithArgPicker?.refreshHistory()
		return newJobId
	}

	function onKeyDown(event: KeyboardEvent) {
		if (open) {
			switch (event.key) {
				case 'Enter':
					if (event.ctrlKey || event.metaKey) {
						event.preventDefault()
						if (layout !== 'page') runPreview(previewArgs.val, undefined)
						else if (chatMode || isRunning) break
						else if (composing) runFromForm()
						else runPreview(previewArgs.val, undefined)
					}
					break

				case 'Escape':
					if (preventEscape) {
						selectInput(undefined)
						event.preventDefault()
						event.stopPropagation()
					}
					break

				case 'Backspace':
				case 'Delete': {
					// With a step of the run selected, where the editor deletes the selected step.
					const target = event.target
					const typing =
						target instanceof HTMLElement &&
						(target.tagName === 'INPUT' ||
							target.tagName === 'TEXTAREA' ||
							target.isContentEditable)
					if (layout === 'page' && showRun && selectedJobStep && !typing) nudgeReadOnly()
					break
				}
			}
		}
	}

	let savedArgs = $state(previewArgs.val)
	let inputSelected: 'captures' | 'history' | 'saved' | undefined = $state(undefined)
	async function selectInput(input, type?: 'captures' | 'history' | 'saved' | undefined) {
		if (!input) {
			previewArgs.val = savedArgs
			inputSelected = undefined
			setTimeout(() => {
				preventEscape = false
			}, 100)
		} else {
			previewArgs.val = input
			inputSelected = type
			preventEscape = true
		}
		// Deselecting restores the args the same way selecting replaced them, so both branches
		// owe the editor an overwrite — it holds a payload for the input being left behind.
		jsonEditor?.setCode(
			argsToJsonPayload(flowStore.val.schema as Schema | undefined, previewArgs.val)
		)
	}

	export function refresh() {
		renderCount++
	}

	async function recordAndTest() {
		lastRecordingJobId = undefined
		await runPreview(previewArgs.val, undefined)
	}

	async function downloadRecording() {
		if (!lastRecordingJobId || downloadingRecording) return
		downloadingRecording = true
		try {
			// A run started before recording mode was enabled captured no flow —
			// fall back to the flow as it is now.
			const recording = await buildFlowRecording(
				opWs!,
				lastRecordingJobId,
				$pathStore,
				recordedFlow ?? extractFlow(previewMode)
			)
			downloadRecordingJson(recording, `flow-recording-${$pathStore.replace(/\//g, '-')}`)
		} catch (e: any) {
			sendUserToast('Could not build the recording', true, undefined, e?.toString())
		} finally {
			downloadingRecording = false
		}
	}

	let scrollableDiv: HTMLDivElement | undefined = $state(undefined)
	function handleScroll() {
		let newScroll = scrollableDiv?.scrollTop ?? 0
		if (newScroll != 0 && render) {
			scrollTop = newScroll
		}
	}

	function onScrollableDivChange() {
		if (scrollTop != 0 && scrollableDiv) {
			scrollableDiv.scrollTop = scrollTop
		}
	}
	$effect(() => {
		scrollableDiv && render && untrack(() => onScrollableDivChange())
	})

	// Page layout: a cancel was asked for and the run has not stopped yet. The run stays
	// "running" until it does, where the drawer reports it stopped at once.
	let canceling = $state(false)

	export async function cancelTest() {
		if (layout === 'page') canceling = true
		else isRunning = false
		try {
			const running = sessionJobId ?? jobId
			running &&
				(await JobService.cancelQueuedJob({
					workspace: opWs ?? '',
					id: running,
					requestBody: {}
				}))
		} catch {}
	}

	export function getLocalModuleStates() {
		return localModuleStates
	}

	export function getLocalDurationStatuses() {
		return localDurationStatuses
	}

	export function getSuspendStatus() {
		return suspendStatus
	}

	export function getIsRunning() {
		return isRunning
	}

	export function getIsOwner() {
		return isOwner
	}

	export function getJob() {
		return job
	}

	// Without the names of steps and branches: a rename leaves the last run current.
	function flowSnapshot() {
		return JSON.stringify(flowStore.val, (key, value) =>
			key === 'summary' ? undefined : withoutEditorRewrites(key, value)
		)
	}

	export function flowHasChanged() {
		return !!lastPreviewFlow && flowSnapshot() != lastPreviewFlow
	}
</script>

<HostWindow onkeydown={onKeyDown} />

{#snippet inputsForm(page: boolean)}
	<div>
		<SchemaFormWithArgPicker
			bind:this={schemaFormWithArgPicker}
			runnableId={$initialPathStore}
			stablePathForCaptures={$initialPathStore || fakeInitialPath}
			runnableType={'FlowPath'}
			workspace={opWs}
			previewArgs={previewArgs.val}
			on:openTriggers
			on:select={(e) => {
				selectInput(e.detail.payload, e.detail?.type)
			}}
			{isValid}
			{jsonView}
			narrow={page}
		>
			<div
				class={page
					? 'flex w-full flex-wrap items-start justify-between gap-x-2'
					: 'w-full flex flex-row justify-between'}
			>
				<InputSelectedBadge
					className={page ? 'whitespace-nowrap' : ''}
					onReject={() => {
						schemaFormWithArgPicker?.resetSelected()
						// Arguments taken from the run on screen were not picked in the picker,
						// so resetting it restores nothing.
						if (page && inputSelected) selectInput(undefined)
					}}
					{inputSelected}
				/>
				<div class="ml-auto flex shrink-0 flex-row gap-2">
					<Toggle
						bind:checked={jsonView}
						size="xs"
						options={{
							right: 'JSON',
							rightTooltip: 'Fill args from JSON'
						}}
						lightMode
						on:change={() => {
							refresh()
						}}
					/>
				</div>
			</div>
			{#if jsonView}
				<div class="py-2" style="height: {Math.max(schemaHeight, 100)}px" data-schema-picker>
					<JsonInputs
						bind:this={jsonEditor}
						on:select={(e) => {
							if (e.detail) {
								previewArgs.val = e.detail
							}
						}}
						initialCode={argsToJsonPayload(
							flowStore.val.schema as Schema | undefined,
							previewArgs.val
						)}
						updateOnBlur={false}
						placeholder={`Write args as JSON.<br/><br/>Example:<br/><br/>{<br/>&nbsp;&nbsp;"foo": "12"<br/>}`}
					/>
				</div>
			{:else}
				{#key renderCount}
					<div
						bind:clientHeight={schemaHeight}
						bind:this={formFields}
						class={page ? '' : 'min-h-[40vh]'}
					>
						<SchemaForm
							noVariablePicker
							compact
							workspace={opWs}
							schema={flowStore.val.schema}
							bind:args={previewArgs.val}
							on:change={() => {
								// On the page the form mounts holding a past run's inputs and reports
								// them: the form's own, saved for when that run is left, must stand.
								if (page && inputSelected === 'history') return
								savedArgs = $state.snapshot(previewArgs.val)
							}}
							bind:isValid
							helperScript={DynamicInput.flowHelperScript(
								flowStore.val.schema?.['x-windmill-dyn-select-code'] as string | undefined,
								flowStore.val.schema?.['x-windmill-dyn-select-lang'] as ScriptLang | undefined,
								$initialPathStore,
								!$roleCaps.code
							)}
						/>
					</div>
				{/key}
			{/if}
		</SchemaFormWithArgPicker>
	</div>
{/snippet}

{#snippet statusViewer(page: boolean, runId: string)}
	<FlowStatusViewer
		bind:this={flowStatusViewer}
		fillHeight={page}
		hideRunTabs={page}
		hideFlowResult={page}
		closableDetails={page && chatMode}
		bind:job
		bind:localModuleStates
		bind:expandedSubflows={previewExpandedSubflows}
		bind:localDurationStatuses
		{suspendStatus}
		hideDownloadInGraph={customUi?.downloadLogs === false}
		wideResults
		bind:flowState={flowStateStore.val}
		workspaceId={opWs}
		jobId={runId}
		onDone={async ({ job: completedJob }) => {
			isRunning = false
			$executionCount = $executionCount + 1
			// Reset 'initial' flags for modules that were part of this flow test,
			// so OutputPicker no longer shows "Run loaded from history"
			for (const mod of completedJob.flow_status?.modules ?? []) {
				if (mod.id) {
					stepHistoryLoader?.resetInitial(mod.id)
				}
			}
			if (recordingMode && completedJob?.id) {
				lastRecordingJobId = completedJob.id
			}
			onRunDone(completedJob)
			onJobDone?.()
		}}
		bind:selectedJobStep
		bind:rightColumnSelect
		bind:isOwner
		{render}
		{customUi}
		showLogsWithResult
		notes={flowStore.val.value.notes}
		groups={flowStore.val.value.groups}
		stepActions={page ? stepActions : undefined}
	/>
{/snippet}

<!-- What can be done with the selected step of the run, over its details. -->
{#snippet stepActions(nodeId: string)}
	{#if !isRunning && editableSelectedStep === nodeId}
		<div
			class="flex shrink-0 flex-wrap items-center gap-2 border-b px-4 py-2"
			data-flow-test-step-actions
		>
			{#if onEditStep}
				<Button
					variant="default"
					unifiedSize="sm"
					startIcon={{ icon: Pencil }}
					title="Switch to Edit, on this step"
					onClick={() => onEditStep?.(nodeId)}
				>
					Edit step {nodeId}
				</Button>
			{/if}
			{#if !chatMode}
				{#if jobId !== undefined && restart.topLevelRestartable}
					<FlowRestartButton
						{jobId}
						unifiedSize="sm"
						selectedJobStep={restart.restartStepId ?? nodeId}
						selectedJobStepType={restart.selectedJobStepType}
						parallelFailedCount={restart.parallelFailedCount}
						parallelUnit={restart.parallelUnit}
						restartBranchNames={restart.restartBranchNames}
						presetIterationN={restart.topLevelLoopIteration}
						iterationCounts={restart.iterationCounts}
						onRestart={(stepId, branchOrIterationN, _flowVersion, failedOnly, fromFailedStep) => {
							runPreview(previewArgs.val, {
								flow_job_id: jobId,
								step_id: stepId,
								branch_or_iteration_n: branchOrIterationN,
								failed_only: failedOnly || undefined,
								from_failed_step: fromFailedStep || undefined
							})
						}}
					/>
				{/if}
				{#if onRunUpTo}
					<Button
						variant="default"
						unifiedSize="sm"
						startIcon={{ icon: Play }}
						title="Run the flow as it is now up to and including this step, with the inputs of this run"
						onClick={() => runUpTo(nodeId)}
					>
						Run up to {nodeId}
					</Button>
				{/if}
			{/if}
		</div>
	{/if}
{/snippet}

{#snippet readOnlyNote()}
	<div
		class="pointer-events-none absolute bottom-4 left-4 z-10 flex items-center gap-2 rounded-md border py-1 pl-2 text-xs shadow-sm transition-colors duration-200 {onEdit
			? 'pr-1'
			: 'pr-2'} {readOnlyNudged
			? 'border-orange-700/30 bg-orange-100 text-orange-700 dark:border-orange-300/30 dark:bg-orange-900 dark:text-orange-200'
			: 'bg-surface text-secondary'}"
		role="status"
		data-flow-test-read-only
	>
		<Lock size={12} class="shrink-0" />
		{readOnlyNudged ? 'This graph is read-only' : 'Read-only'}
		{#if onEdit}
			<Button
				variant="default"
				unifiedSize="xs"
				wrapperClasses="pointer-events-auto"
				btnClasses="bg-surface"
				startIcon={{ icon: Pencil }}
				title="Switch to Edit to change the flow"
				onClick={onEdit}
			>
				Edit the flow
			</Button>
		{/if}
	</div>
{/snippet}

{#if layout === 'page'}
	<!-- A sunken canvas under both graphs of Test mode tells them from the editor's, which
	     can be edited. The graph paints its own background, hence the reach into it. -->
	<div
		class="flex h-full w-full flex-col bg-surface [&_#flow-graph-v2]:!bg-surface-sunken"
		id="flow-preview-content"
	>
		{#if render}
			<div
				class="flex min-h-10 shrink-0 flex-wrap items-center gap-x-2 gap-y-1 border-b px-2 py-1 outline-none focus-visible:ring-2 focus-visible:ring-inset focus-visible:ring-blue-300"
				data-flow-test-bar
				role="group"
				aria-label="Test run"
				tabindex="-1"
				bind:this={bar}
			>
				{#if !isRunning}
					<!-- A run picked here replaces the one the viewer follows, so it is offered
					     only once nothing is in flight. -->
					<FlowTestRunPicker
						path={$initialPathStore == '' ? $pathStore : $initialPathStore}
						workspace={opWs}
						shownJobId={showRun ? jobId : undefined}
						{partialRuns}
						onSelect={showRunFromHistory}
					/>
				{/if}
				{#if showRun && job}
					<!-- One line, where the drawer has the expandable header card: the bar keeps
					     its height from the form to the run, and the run page holds the rest. -->
					<div class="flex min-w-0 items-center gap-2" data-flow-test-run>
						<JobStatus {job} />
						{#if partialRuns[job.id]}
							<Badge color="indigo">Up to step {partialRuns[job.id]}</Badge>
						{/if}
						{#if pickedFromHistory}
							<Button
								variant="default"
								unifiedSize="xs"
								endIcon={{ icon: X }}
								title={sessionJobId ? 'Back to the last run started here' : 'Leave this past run'}
								onClick={leavePastRun}
							>
								Past run
							</Button>
						{/if}
						<span class="truncate text-xs text-secondary">
							Started <TimeAgo date={job.started_at ?? job.created_at ?? ''} />
						</span>
						<a
							href={`/run/${job.id}?workspace=${job.workspace_id}`}
							target="_blank"
							rel="noopener noreferrer"
							class="flex shrink-0 items-center gap-1 text-xs"
							title="Open the run page"
						>
							{truncateRev(job.id, 8)}
							<ExternalLink size={10} />
						</a>
					</div>
				{:else if showRun}
					<Loader2 size={14} class="animate-spin text-secondary" />
				{:else if chatMode}
					<span class="truncate text-xs text-secondary">Send a message to run the flow</span>
				{:else}
					<span class="truncate text-xs text-secondary">
						New run: fill the inputs, then press Run
					</span>
				{/if}
				<!-- One group, so that a narrow bar wraps the run's actions together onto a second
				     row, at the end of it. -->
				<div class="ml-auto flex min-w-0 flex-wrap items-center justify-end gap-x-2 gap-y-1">
					{#if showRun && editedSinceRun && !isRunning}
						<div class="flex min-w-0 max-w-md" data-flow-test-edited>
							{#if onShowChanges}
								<Button
									variant="default"
									tone={behaviourEditedSinceRun ? 'warning' : undefined}
									unifiedSize="sm"
									wrapperClasses="min-w-0 shrink"
									btnClasses="min-w-0"
									startIcon={{ icon: behaviourEditedSinceRun ? AlertTriangle : Info }}
									title="The graph shows the flow as this run executed it. Open the diff with the flow as it is now."
									onClick={showChanges}
								>
									<span class="truncate">{editedNotice}</span>
									<span class="shrink-0 underline">View diff</span>
								</Button>
							{:else}
								<span
									class="flex min-w-0 items-center gap-1.5 rounded border border-orange-700/30 bg-orange-100 px-2 py-1 text-xs text-orange-700 dark:border-orange-300/30 dark:bg-orange-900/40 dark:text-orange-200"
									title="The graph shows the flow as this run executed it, not as it is now."
								>
									<AlertTriangle size={12} class="shrink-0" />
									<span class="truncate">{editedNotice}</span>
								</span>
							{/if}
						</div>
					{/if}
					{#if isRunning}
						{#if recordingMode}
							<span class="flex items-center gap-1 text-xs font-medium text-red-500">
								<Circle size={8} fill="currentColor" /> Recording
							</span>
						{/if}
						<Button
							variant="accent"
							destructive
							unifiedSize="sm"
							loading={true}
							clickableWhileLoading
							onClick={() => cancelTest()}
						>
							{canceling ? 'Canceling' : 'Cancel run'}
						</Button>
					{:else if showRun && !chatMode}
						{#if lastRecordingJobId && recordingMode}
							<Button
								variant="subtle"
								unifiedSize="sm"
								title="Download recording"
								onClick={downloadRecording}
								loading={downloadingRecording}
								startIcon={{ icon: Download }}
							>
								Download recording
							</Button>
						{/if}
						{#if partialRunStep}
							<Button
								variant="default"
								unifiedSize="sm"
								title="Run every step of the flow, with the inputs of this run"
								onClick={runWholeFlow}
							>
								Run the whole flow
							</Button>
						{/if}
						<Button
							variant={behaviourEditedSinceRun ? 'accent-secondary' : 'default'}
							unifiedSize="sm"
							startIcon={{ icon: RefreshCw }}
							title="Run the flow as it is now, with the inputs of this run"
							onClick={runAgain}
							id="flow-test-run-again"
						>
							Run again
							{#if partialRunStep}
								<Badge baseClass="ml-1" color="indigo">up to {partialRunStep}</Badge>
							{/if}
						</Button>
						<Button
							variant="default"
							unifiedSize="sm"
							startIcon={{ icon: Plus }}
							title={pickedFromHistory
								? "Open the inputs form, filled with this run's inputs, to change them"
								: 'Open the inputs form, to change the inputs'}
							onClick={() => newRun()}
							id="flow-test-new-run"
						>
							New run
						</Button>
					{/if}
				</div>
			</div>
		{/if}
		<div class="min-h-0 flex-1" bind:clientWidth={bodyWidth}>
			<Splitpanes horizontal={stacked}>
				<Pane size={render && sidePaneOpen ? 100 - sidePaneSize : 100} minSize={30}>
					<div class="flex h-full min-h-0 flex-col">
						{#if render && !showRun}
							<div class="min-h-0 flex-1 p-2">
								<!-- svelte-ignore a11y_no_static_element_interactions -->
								<div
									class="relative h-full overflow-hidden rounded-md border bg-surface-secondary"
									bind:clientHeight={composeGraphHeight}
									ondblclick={nudgeOnGraphPress}
									oncontextmenu={nudgeOnGraphPress}
								>
									{@render readOnlyNote()}
									{#if composeGraphHeight > 0}
										<FlowGraphV2
											selectionManager={composeSelection}
											notSelectable
											triggerNode={true}
											minHeight={composeGraphHeight}
											maxHeight={composeGraphHeight}
											fitOnLoad
											earlyStop={flowStore.val.value?.skip_expr !== undefined}
											cache={flowStore.val.value?.cache_ttl !== undefined}
											modules={flowStore.val.value?.modules ?? []}
											linkedToolsPath={$pathStore}
											notes={flowStore.val.value?.notes ?? []}
											groups={flowStore.val.value?.groups}
											failureModule={flowStore.val.value?.failure_module}
											preprocessorModule={flowStore.val.value?.preprocessor_module}
											chatInputEnabled={chatMode}
											allowSimplifiedPoll={false}
											workspace={opWs}
										/>
									{/if}
								</div>
							</div>
						{/if}
						<!-- svelte-ignore a11y_no_static_element_interactions -->
						<div
							class="{showRun
								? 'flex'
								: 'hidden'} relative min-h-0 flex-1 flex-col gap-2 px-2 pb-2 pt-2"
							ondblclick={nudgeOnGraphPress}
							oncontextmenu={nudgeOnGraphPress}
						>
							{@render readOnlyNote()}
							{#if jobId}
								<FlowProgressBar
									{job}
									bind:this={flowProgressBar}
									slim
									textPosition="bottom"
									showStepId
									stepStates={localModuleStates}
									waitingNested={Object.keys(suspendStatus?.val ?? {}).length > 0}
								/>
							{/if}
							{#if job}
								<FlowExecutionStatus
									{job}
									{isOwner}
									innerModules={job?.flow_status?.modules}
									{suspendStatus}
								/>
							{/if}
							{#if jobId}
								{@render statusViewer(true, jobId)}
							{/if}
						</div>
					</div>
				</Pane>
				{#if render && sidePaneOpen}
					<Pane size={sidePaneSize} minSize={25}>
						{#if chatMode}
							<div class="flex h-full flex-col overflow-auto p-2">
								<FlowChat
									onRunFlow={async (userMessage, conversationId, additionalInputs) => {
										// Its own run's id, not `jobId`: several test chats can start a run at
										// once, and `jobId` is whichever started last.
										const started = await runPreview(
											{ user_message: userMessage, ...(additionalInputs ?? {}) },
											undefined,
											conversationId
										)
										return started ?? ''
									}}
									conversationKind="test"
									frame="boxed"
									path={$pathStore}
									identity={$initialPathStore || fakeInitialPath}
									inputSchema={flowStore.val.schema}
									flowModules={flowStore.val.value?.modules}
								/>
							</div>
						{:else}
							<div class="flex h-full flex-col" data-flow-test-form>
								<div class="flex shrink-0 items-center justify-between gap-2 border-b px-4 py-2">
									<h3 class="text-sm font-semibold text-emphasis">New run</h3>
									{#if jobId !== undefined}
										<Button
											variant="subtle"
											unifiedSize="sm"
											startIcon={{ icon: X }}
											onClick={() => (composing = false)}
										>
											Back to the run
										</Button>
									{/if}
								</div>
								<div class="min-h-0 flex-1 overflow-auto px-4 pt-3">
									{@render inputsForm(true)}
									{#if !jsonView && Object.keys(flowStore.val.schema?.properties ?? {}).length === 0}
										<p class="text-xs text-secondary">This flow takes no input.</p>
									{/if}
								</div>
								<div class="flex shrink-0 flex-col gap-1.5 border-t px-4 py-3">
									{#if invalidWarned}
										<p class="text-xs text-red-600 dark:text-red-400" role="alert">
											An input is missing or invalid. Fix it, or press Run once more to run anyway.
										</p>
									{/if}
									<div class="flex items-center gap-2">
										<Button
											variant="accent"
											startIcon={{ icon: Play }}
											unifiedSize="md"
											wrapperClasses="grow"
											btnClasses="w-full"
											onClick={() => runFromForm()}
											id="flow-editor-test-flow-drawer"
											shortCut={{ Icon: CornerDownLeft }}
										>
											{#if previewMode == 'upTo'}
												Run up to
												<Badge baseClass="ml-1" color="indigo">
													{upToId ?? selectionManager.getSelectedId()}
												</Badge>
											{:else if recordingMode}
												Run and record
											{:else}
												Run
											{/if}
										</Button>
										{#if previewMode == 'upTo'}
											<Button
												variant="subtle"
												unifiedSize="md"
												onClick={() => (previewMode = 'whole')}
											>
												Run the whole flow instead
											</Button>
										{/if}
									</div>
								</div>
							</div>
						{/if}
					</Pane>
				{/if}
			</Splitpanes>
		</div>
	</div>
{:else}
	<div class="flex flex-col space-y-2 h-screen bg-surface py-2 w-full" id="flow-preview-content">
		{#if render}
			<div class="flex flex-row w-full items-center gap-x-2 px-4">
				<div class="w-8">
					<Button
						on:click={() => dispatch('close')}
						startIcon={{ icon: X }}
						iconOnly
						unifiedSize="md"
						variant="default"
						btnClasses="hover:bg-surface-hover  bg-surface-secondaryw-8 h-8 rounded-full p-0"
					/>
				</div>

				{#if isRunning}
					<div class="mx-auto flex items-center gap-2">
						<Button
							variant="accent"
							destructive
							on:click={async () => {
								cancelTest()
							}}
							unifiedSize="md"
							btnClasses="w-full max-w-lg"
							loading={true}
							clickableWhileLoading
						>
							Cancel
						</Button>
						{#if recordingMode}
							<span class="text-xs text-red-500 font-medium flex items-center gap-1">
								<Circle size={8} fill="currentColor" /> Recording
							</span>
						{/if}
					</div>
				{:else}
					<div class="grow justify-center flex flex-row gap-2 items-center">
						{#if jobId !== undefined && selectedJobStep !== undefined && restart.topLevelRestartable}
							<!--
							Nested-step restart is intentionally not surfaced from the editor
							preview: the chain needs `flow_job_id` resolved at every level,
							which only the backend can do (by walking the original
							execution). Users who want nested restart should use the run
							page, which goes through the dedicated restart API.
						-->
							<FlowRestartButton
								{jobId}
								selectedJobStep={restart.restartStepId ?? selectedJobStep}
								selectedJobStepType={restart.selectedJobStepType}
								parallelFailedCount={restart.parallelFailedCount}
								parallelUnit={restart.parallelUnit}
								restartBranchNames={restart.restartBranchNames}
								presetIterationN={restart.topLevelLoopIteration}
								iterationCounts={restart.iterationCounts}
								onRestart={(
									stepId,
									branchOrIterationN,
									_flowVersion,
									failedOnly,
									fromFailedStep
								) => {
									runPreview(previewArgs.val, {
										flow_job_id: jobId,
										step_id: stepId,
										branch_or_iteration_n: branchOrIterationN,
										failed_only: failedOnly || undefined,
										from_failed_step: fromFailedStep || undefined
									})
								}}
							/>
						{/if}
						{#if !flowStore.val.value?.chat_input_enabled}
							<Button
								variant="accent"
								startIcon={{ icon: isRunning ? RefreshCw : Play }}
								size="sm"
								btnClasses="w-full max-w-lg"
								on:click={() =>
									recordingMode ? recordAndTest() : runPreview(previewArgs.val, undefined)}
								id="flow-editor-test-flow-drawer"
								shortCut={{ Icon: CornerDownLeft }}
							>
								{#if previewMode == 'upTo'}
									Test up to
									<Badge baseClass="ml-1" color="indigo">
										{selectionManager.getSelectedId()}
									</Badge>
								{:else if recordingMode}
									Test flow and record
								{:else}
									Test flow
								{/if}
							</Button>
						{/if}
						{#if lastRecordingJobId && recordingMode}
							<Button
								variant="subtle"
								unifiedSize="sm"
								title="Download recording"
								on:click={downloadRecording}
								loading={downloadingRecording}
								startIcon={{ icon: Download }}
							>
								Download recording
							</Button>
						{/if}
					</div>
				{/if}
			</div>
		{/if}
		<div
			bind:this={scrollableDiv}
			class="overflow-y-auto grow flex flex-col pt-4 px-4"
			onscroll={(e) => handleScroll()}
		>
			{#if render}
				{#if flowStore.val.value?.chat_input_enabled}
					<div class="flex flex-row justify-center w-full mb-6">
						<FlowChat
							onRunFlow={async (userMessage, conversationId, additionalInputs) => {
								// Its own run's id, not `jobId`: several test chats can start a run at
								// once, and `jobId` is whichever started last.
								const started = await runPreview(
									{ user_message: userMessage, ...(additionalInputs ?? {}) },
									undefined,
									conversationId
								)
								return started ?? ''
							}}
							conversationKind="test"
							frame="boxed"
							path={$pathStore}
							identity={$initialPathStore || fakeInitialPath}
							inputSchema={flowStore.val.schema}
							flowModules={flowStore.val.value?.modules}
						/>
					</div>
				{:else}
					{@render inputsForm(false)}
				{/if}
			{/if}
			<!-- The rule divides the inputs form from its results. Chat mode has no form: the
		     chat is its own panel, and a second line right under it reads as a stray edge. -->
			<div
				class="pt-4 flex flex-col relative {flowStore.val.value?.chat_input_enabled
					? ''
					: 'border-t'}"
			>
				{#if flowHasChanged()}
					<div class="pb-2">
						<div
							class="text-xs bg-orange-100 text-orange-700 border border-orange-700/30 p-2 flex items-center gap-2 rounded"
						>
							<AlertTriangle size={12} /> Flow changed since last preview
							<div class="flex"></div>
						</div>
					</div>
				{/if}

				<div class="w-full flex pb-2 items-start justify-between gap-4">
					{#if job}
						<JobDetailHeader {job} compact={true} />
					{:else}
						<div></div> <!-- empty div to keep the same layout -->
					{/if}
					<FlowHistoryJobPicker
						selectInitial={jobId == undefined}
						newFlow={$initialPathStore === ''}
						on:select={(e) => {
							if (!currentJobId) {
								currentJobId = jobId
							}
							const detail = e.detail
							jobId = detail.jobId
							if (detail.initial && stepHistoryLoader?.flowJobInitial === undefined) {
								stepHistoryLoader?.setFlowJobInitial(detail.initial)
							}
						}}
						on:unselect={() => {
							jobId = currentJobId
							currentJobId = undefined
						}}
						path={$initialPathStore == '' ? $pathStore : $initialPathStore}
						bind:loading={loadingHistory}
					/>
				</div>

				{#if jobId}
					<FlowProgressBar
						{job}
						bind:this={flowProgressBar}
						slim
						textPosition="bottom"
						showStepId
						stepStates={localModuleStates}
						waitingNested={Object.keys(suspendStatus?.val ?? {}).length > 0}
					/>
				{/if}

				{#if job}
					<div class="w-full my-6">
						<FlowExecutionStatus
							{job}
							{isOwner}
							innerModules={job?.flow_status?.modules}
							{suspendStatus}
						/>
					</div>
				{/if}
				<!-- svelte-ignore a11y_click_events_have_key_events -->
				{#if jobId}
					{#if stepHistoryLoader?.flowJobInitial}
						<!-- svelte-ignore a11y_no_static_element_interactions -->
						<div
							onclick={() => {
								stepHistoryLoader?.setFlowJobInitial(false)
							}}
							class="cursor-pointer h-full hover:bg-gray-500/20 dark:hover:bg-gray-500/20 dark:bg-gray-500/80 rounded bg-gray-500/40 absolute top-0 left-0 w-full z-50"
						>
							<div class="text-center text-primary text-lg py-2 pt-20"
								><span class="font-bold border p-2 bg-surface-secondary rounded-md"
									>Previous run of this flow from history</span
								></div
							>
						</div>
					{/if}
					{@render statusViewer(false, jobId)}
				{:else if loadingHistory}
					<div class="italic text-primary h-full grow mx-auto flex flex-row items-center gap-2">
						<Loader2 class="animate-spin" /> <span> Loading history... </span>
					</div>
				{:else}
					<div class="italic text-tertiary h-full grow mx-auto flex flex-row items-center">
						Flow status will display here
					</div>
				{/if}
			</div>
		</div>
	</div>
{/if}
