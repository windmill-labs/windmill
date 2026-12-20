<script lang="ts">
	import { type Job } from '$lib/gen'
	import { chosenBranches } from './flowRunBranches'
	import { ChevronDown } from 'lucide-svelte'
	import { MeltButton } from '../meltComponents'
	import { isAuthoredStep } from './flowTree'
	import RunItemMenu from './RunItemMenu.svelte'
	import { stepMark } from '../graph/flowSketch'
	import ProgressBar from '../progressBar/ProgressBar.svelte'
	import { forLater } from '$lib/forLater'
	import { waitingRequest } from '../agentRequest'
	import type { Snippet } from 'svelte'
	import type { GraphModuleState } from '../graph'
	import { displayDate } from '$lib/utils'

	interface Props {
		job?: Job | undefined
		currentSubJobProgress?: number | undefined
		class?: string
		slim?: boolean
		textPosition?: 'top' | 'bottom'
		// Prefer step ID over step index when both are available
		showStepId?: boolean
		/** The run graph's step states, which say why a step that has not started is waiting. */
		stepStates?: Record<string, GraphModuleState>
		barAction?: Snippet
		onSelectStep?: (id: string) => void
		errorAction?: Snippet
		branchOutcome?: Snippet<[id: string, name: string]>
		/** A run nested under this one waits on an approval, which its own steps don't show. */
		waitingNested?: boolean
		/** Name each segment, on hover, after the top-level step it stands for. */
		namedSegments?: boolean
		quiet?: boolean
	}

	let {
		job = undefined,
		currentSubJobProgress = $bindable(undefined),
		class: className,
		slim = false,
		textPosition = 'top',
		showStepId = false,
		stepStates = undefined,
		barAction,
		onSelectStep,
		errorAction,
		branchOutcome,
		waitingNested = false,
		namedSegments = false,
		quiet = false
	}: Props = $props()

	const steps = $derived(onSelectStep ? (job?.raw_flow?.modules?.filter(isAuthoredStep) ?? []) : [])
	function stepEntries() {
		const states = new Map(job?.flow_status?.modules?.map((status) => [status.id, status]))
		const names = {
			completed: 'Succeeded',
			failed: 'Failed',
			skipped: 'Skipped',
			waiting: 'Waiting',
			active: 'Running',
			unstarted: 'Not run'
		}
		return steps.map((step) => {
			const mark = stepMark(states.get(step.id), job)
			return { id: step.id, label: step.summary?.trim() || step.id, status: mark && names[mark] }
		})
	}

	const paths = $derived(chosenBranches(job))
	const branch = $derived(paths.size === 1 ? paths.entries().next().value : undefined)
	const iterations = $derived.by(() => {
		if (!branch || branchOutcome || job?.type !== 'CompletedJob' || !job.success) return
		const loops = job.raw_flow?.modules.filter(
			(m) => m.value.type === 'forloopflow' || m.value.type === 'whileloopflow'
		)
		if (loops?.length !== 1) return
		const loop = job.flow_status?.modules?.find((m) => m.id === loops[0].id)
		if (loop?.type === 'Success' && !loop.skipped) return loop.flow_jobs?.length
	})

	let segmentTitles = $derived.by(() => {
		if (!namedSegments) return undefined
		const ran = job?.raw_flow?.modules ?? []
		return (job?.flow_status?.modules ?? []).map((m) => {
			const summary = ran.find((r) => r.id === m.id)?.summary
			const label = summary ? `${m.id} · ${summary}` : (m.id ?? '')
			const path = m.id && paths.get(m.id)
			return path ? `${label} · Took “${path}”` : label
		})
	})

	// The current step, or a step waiting inside it when it is a subflow.
	let waitingText = $derived.by(() => {
		const current = job?.flow_status?.modules?.[job.flow_status.step]?.id
		if (!current || !stepStates) return undefined
		const inside = `subflow:${current}:`
		const retrying = Object.entries(stepStates).find(
			([key, s]) =>
				(key === current || key.startsWith(inside)) &&
				(s.type === 'WaitingForExecutor' || s.type === 'InProgress') &&
				(s.retries ?? 0) > 0
		)
		if (retrying) {
			const [key, s] = retrying
			const n = s.retries ?? 0
			return `Retrying step '${key.split(':').pop()}', ${n} failed attempt${n === 1 ? '' : 's'}`
		}
		const found = Object.entries(stepStates).find(
			([key, s]) =>
				(key === current || key.startsWith(inside)) &&
				s.type === 'WaitingForExecutor' &&
				s.waiting_reason
		)
		if (!found) return undefined
		const [key, s] = found
		const step = key.split(':').pop()
		const until = displayDate(s.scheduled_for, true)
		return s.waiting_reason === 'sleep'
			? `Sleeping before step '${step}' until ${until}`
			: `Step '${step}' held by concurrency limit, next check by ${until}`
	})

	let error = $state<number | 'flow'>()
	let index = $state(0)
	let subIndex: number | undefined = $state(undefined)
	let subLength: number | undefined = $state(undefined)
	let length = $state(1)
	let nextInProgress = $state(false)
	let subIndexIsPercent: boolean = $state(false)
	let currentStepId: string | undefined = $state(undefined)
	let isWaitingForEvents = $state(false)
	let isCanceled = $state(false)
	let isScheduled = $state(false)
	let isSkipped = $state(false)

	let progressBar = $state<ProgressBar | undefined>(undefined)

	function updateJobProgress(job: Job) {
		// Check if job is scheduled for later
		const isJobScheduled = Boolean(
			'running' in job && 'scheduled_for' in job && job.scheduled_for && forLater(job.scheduled_for)
		)
		isScheduled = isJobScheduled

		const modules = job.flow_status?.modules ?? []

		let subStepIndex: undefined | number = undefined
		let subStepLength: undefined | number = undefined
		let newError: number | undefined = undefined
		let newNextInProgress = false

		let maxDone = Math.max(job?.flow_status?.step ?? 0, 0)
		let newCurrentStepId: string | undefined = undefined
		let newIsWaitingForEvents = false

		// Error handler (failure_module) was triggered: backend sets step >= modules.length
		// and runs the failure_module. Clamp progress to the failed module so the bar shows
		// the error indicator at the correct position instead of overflowing past 100%.
		if (
			maxDone >= modules.length &&
			job?.flow_status?.failure_module?.type !== 'WaitingForPriorSteps'
		) {
			const failedIdx = modules.findIndex((m) => m?.type === 'Failure')
			if (failedIdx >= 0) {
				newError = failedIdx
				maxDone = failedIdx + 1
			} else {
				maxDone = modules.length
			}
		}

		if (modules.length > maxDone) {
			const nextModule = modules[maxDone]
			if (nextModule.type === 'InProgress' && waitingRequest(nextModule)) {
				// An agent waiting on a person reads like an approval step.
				newIsWaitingForEvents = true
				if (nextModule.id) {
					newCurrentStepId = nextModule.id
				}
			} else if (nextModule.type === 'InProgress') {
				newNextInProgress = true
				// Get the step ID if available
				if (nextModule.id) {
					newCurrentStepId = nextModule.id
				}
			} else if (nextModule.type === 'WaitingForEvents') {
				newIsWaitingForEvents = true
				// Get the step ID if available for waiting events
				if (nextModule.id) {
					newCurrentStepId = nextModule.id
				}
			}
		}

		let module = modules[maxDone]
		if (module) {
			if (module.type === 'Failure' || (module.type === 'Success' && job['success'] === false)) {
				newError = maxDone
				maxDone = maxDone + 1
			}
		}
		subIndexIsPercent = false

		// Loop is still iterating
		if (module?.iterator) {
			const stepIndex = module.iterator.index || 0
			const stepLength = module.iterator.itered_len || 0
			if (module.iterator.index != undefined) {
				subStepIndex = stepIndex
				subStepLength = stepLength
			}
		} else if (module?.branchall) {
			subStepIndex = module.branchall.branch
			subStepLength = module.branchall.len
		} else if (module?.progress) {
			const clamp = (num, min, max) => Math.min(Math.max(num, min), max)
			subStepIndex = clamp(module?.progress, subIndex ?? 0, 99)
			//                  Jitter protection >^^^^^^^^
			subStepLength = 100
			subIndexIsPercent = true
			currentSubJobProgress = subStepIndex
		} else {
			currentSubJobProgress = undefined
		}

		// A preprocessor can fail before the first segment starts.
		error =
			newError ??
			(job.type === 'CompletedJob' && job.success === false && !job.canceled ? 'flow' : undefined)
		subLength = subStepLength ? Math.max(subStepLength, 1) : undefined
		subIndex = subStepIndex
		length = Math.max(modules.length, 1)
		const newIsSkipped = 'is_skipped' in job && Boolean(job.is_skipped)
		// Early-stop completion: stop_after_if (without 'label as skipped') ends the flow
		// with step < modules.length. Without this, the bar stays at < 100% with 'Running'.
		if (
			'success' in job &&
			job.success === true &&
			!newIsSkipped &&
			newError === undefined &&
			maxDone < modules.length
		) {
			index = modules.length
		} else {
			index = maxDone
		}
		nextInProgress = newNextInProgress
		currentStepId = newCurrentStepId
		isWaitingForEvents = newIsWaitingForEvents
		isCanceled = job?.canceled || false
		isSkipped = newIsSkipped
	}

	export function reset() {
		progressBar?.resetP()
		error = undefined
		subIndex = undefined
		subLength = undefined
		length = 1
		index = 0
		currentStepId = undefined
		isWaitingForEvents = false
		isCanceled = false
		isScheduled = false
		isSkipped = false
	}
	$effect(() => {
		job && updateJobProgress(job)
	})
</script>

{#snippet findStep()}
	<RunItemMenu
		unit="Step"
		count={steps.length}
		entries={stepEntries}
		onChoose={(id) => onSelectStep?.(id)}
	>
		{#snippet trigger(builder)}
			<MeltButton
				meltElement={builder}
				type="button"
				class="inline-flex items-center gap-1 rounded-md px-2 py-1 text-xs font-medium text-primary hover:bg-surface-hover focus-visible:ring-2 focus-visible:ring-accent"
				title="Find a step by name or number"
			>
				<span class="sr-only">Find a step, </span>{steps.length} steps <ChevronDown size={16} />
			</MeltButton>
		{/snippet}
	</RunItemMenu>
{/snippet}

{#snippet outcome()}
	{#if branch}
		{#if branchOutcome}
			{@render branchOutcome(branch[0], branch[1])}
		{:else}
			<span class="min-w-0 break-words">Took “{branch[1]}”</span>
			{#if iterations != null}
				<span>· {iterations} {iterations === 1 ? 'iteration' : 'iterations'}</span>
			{/if}
		{/if}
	{/if}
{/snippet}

<ProgressBar
	bind:this={progressBar}
	{length}
	{index}
	{nextInProgress}
	{subLength}
	{subIndex}
	{error}
	{subIndexIsPercent}
	{slim}
	class={className}
	{textPosition}
	stepId={currentStepId}
	stepSummary={quiet && currentStepId
		? job?.raw_flow?.modules?.find((step) => step.id === currentStepId)?.summary?.trim()
		: undefined}
	{showStepId}
	isWaitingForEvents={isWaitingForEvents || waitingNested}
	{isCanceled}
	{isScheduled}
	{isSkipped}
	{waitingText}
	barAction={barAction ?? (steps.length > 6 ? findStep : undefined)}
	{errorAction}
	outcome={branch ? outcome : undefined}
	{segmentTitles}
	{quiet}
/>
