<script lang="ts">
	import type { Job } from '$lib/gen'
	import type { DurationStatus, GraphModuleState } from './graph'
	import FlowLogViewer from './FlowLogViewer.svelte'
	import { TimelineCompute } from '$lib/timelineCompute.svelte'
	import { onMount, untrack } from 'svelte'
	import { SvelteMap } from 'svelte/reactivity'
	import { ChangeTracker } from '$lib/svelte5Utils.svelte'
	import { readFieldsRecursively } from '$lib/utils'
	import { ChevronDown, FoldVertical, Keyboard, UnfoldVertical } from 'lucide-svelte'
	import { Button } from './common'
	import Checkbox from './common/checkbox/Checkbox.svelte'
	import OnChange from './common/OnChange.svelte'
	import { Popover, Tooltip } from './meltComponents'

	interface Props {
		job: Partial<Job>
		keptSteps: ReadonlySet<string>
		localDurationStatuses?: Record<string, DurationStatus>
		workspaceId: string | undefined
		render: boolean
		localModuleStates: Record<string, GraphModuleState>
		onSelectedIteration?: (
			detail:
				| { id: string; index: number; manuallySet: true; moduleId: string }
				| { manuallySet: false; moduleId: string }
		) => Promise<void>
	}

	let {
		job,
		keptSteps,
		localModuleStates,
		localDurationStatuses,
		workspaceId,
		render,
		onSelectedIteration
	}: Props = $props()

	let expandedRows: Record<string, boolean> = $state({})
	let allExpanded = $state(true)
	let showResultsInputs = $state(false)
	let showTimeline = $state(false)
	let showSystemLogs = $state(false)
	const resolvedLogs = new SvelteMap<string, string>()
	let currentId = $state<string>()
	let tree: HTMLDivElement

	// Timeline state
	let timelineCompute = $state<TimelineCompute | undefined>(undefined)

	onMount(() => {
		timelineCompute = new TimelineCompute(
			modules.map((m) => m.id),
			localDurationStatuses ?? {},
			job.type === 'CompletedJob'
		)
		return () => {
			timelineCompute?.destroy()
		}
	})

	// Derived timeline values
	const timelineMin = $derived(timelineCompute?.min ?? undefined)
	const timelineTotal = $derived(timelineCompute?.total ?? undefined)
	const timelineItems = $derived(timelineCompute?.items ?? undefined)
	const timelineNow = $derived(timelineCompute?.now ?? Date.now())

	let moduleTracker = new ChangeTracker($state.snapshot(untrack(() => job).raw_flow?.modules ?? []))
	$effect(() => {
		readFieldsRecursively(job.raw_flow?.modules ?? [])
		untrack(() => moduleTracker.track($state.snapshot(job.raw_flow?.modules ?? [])))
	})
	let modules = $derived.by(() => {
		moduleTracker.counter
		return untrack(() => job.raw_flow?.modules ?? [])
	})

	function toggleExpanded(id: string) {
		expandedRows[id] = !(expandedRows[id] ?? allExpanded)
	}

	function toggleExpandAll() {
		allExpanded = !allExpanded
		expandedRows = {}
		currentId = undefined
	}

	function handleKeydown(event: KeyboardEvent) {
		const target = event.target as HTMLElement
		if (target !== tree && !target.matches('[data-nav-id], [data-nav-toggle]')) return

		// The rendered tree already accounts for collapsed parents and the selected loop iteration.
		const rows = Array.from(tree.querySelectorAll<HTMLElement>('[data-nav-id]'))
		const index = rows.findIndex((row) => row.dataset.navId === currentId)
		let next: HTMLElement | undefined
		switch (event.key) {
			case 'ArrowDown':
				next = rows[index + 1]
				break
			case 'ArrowUp':
				next = rows[index < 0 ? rows.length - 1 : index - 1]
				break
			case 'Enter':
				if (currentId && rows[index]?.hasAttribute('aria-expanded')) toggleExpanded(currentId)
				break
			default:
				return
		}
		event.preventDefault()
		if (next) {
			currentId = next.dataset.navId
			next.focus({ preventScroll: true })
			next.scrollIntoView({ block: 'nearest' })
		}
	}

	function select(id: string) {
		currentId = id
	}

	let lastJobId: string | undefined = $state(untrack(() => job).id)

	function updateJobId() {
		if (job.id !== lastJobId) {
			lastJobId = job.id
			resolvedLogs.clear()
			expandedRows = {}
			allExpanded = true
			currentId = undefined
			timelineCompute?.reset()
		}
	}

	$effect.pre(() => {
		job.id
		untrack(() => {
			job.id && updateJobId()
		})
	})
</script>

<OnChange
	key={localDurationStatuses}
	onChange={() => {
		timelineCompute?.updateInputs(
			modules.map((m) => m.id),
			localDurationStatuses ?? {},
			job.type === 'CompletedJob'
		)
	}}
/>

<div
	class="w-full rounded-md overflow-clip border bg-surface-tertiary [container-type:inline-size]"
>
	{#if render}
		<div
			class="sticky top-0 z-10 flex flex-wrap items-center gap-x-2 gap-y-1 px-3 py-1 border-b bg-surface-tertiary text-xs text-primary"
		>
			<label class="flex cursor-pointer items-center gap-2">
				<Checkbox checked={showSystemLogs} onClick={() => (showSystemLogs = !showSystemLogs)} />
				System logs
			</label>
			<Popover
				placement="bottom-start"
				triggerAttrs={{ 'aria-label': 'View options' }}
				class="flex h-7 shrink-0 items-center gap-1.5 rounded-md px-2 text-xs font-normal text-primary hover:bg-surface-hover data-[state=open]:bg-surface-secondary"
				contentClasses="p-1 border"
			>
				{#snippet trigger()}
					View
					{#if showTimeline || showResultsInputs}
						<span class="text-secondary">({Number(showTimeline) + Number(showResultsInputs)})</span>
					{/if}
					<ChevronDown size={12} class="text-secondary" />
				{/snippet}
				{#snippet content()}
					<label
						class="flex cursor-pointer items-center gap-2 rounded px-2 py-1.5 text-xs text-primary hover:bg-surface-hover"
					>
						<Checkbox checked={showTimeline} onClick={() => (showTimeline = !showTimeline)} />
						Timeline
					</label>
					<label
						class="flex cursor-pointer items-center gap-2 rounded px-2 py-1.5 text-xs text-primary hover:bg-surface-hover"
					>
						<Checkbox
							checked={showResultsInputs}
							onClick={() => (showResultsInputs = !showResultsInputs)}
						/>
						Inputs and results
					</label>
				{/snippet}
			</Popover>
			<div class="ml-auto flex items-center gap-2">
				<Tooltip>
					{#snippet text()}
						Use ↑ and ↓ to move between rows and Enter to expand or collapse.
					{/snippet}
					<Keyboard size={16} class="text-secondary" />
				</Tooltip>
				<Button
					variant="subtle"
					unifiedSize="xs"
					startIcon={{ icon: allExpanded ? FoldVertical : UnfoldVertical }}
					onClick={toggleExpandAll}
				>
					{allExpanded ? 'Collapse all' : 'Expand all'}
				</Button>
			</div>
		</div>
	{/if}
	<div
		bind:this={tree}
		role="tree"
		aria-label="Flow logs"
		class="[&_[data-nav-id]]:scroll-mt-16"
		tabindex="0"
		onkeydown={handleKeydown}
	>
		<FlowLogViewer
			{modules}
			{keptSteps}
			{localModuleStates}
			rootJob={job}
			{expandedRows}
			{allExpanded}
			{showTimeline}
			{showResultsInputs}
			{toggleExpanded}
			{onSelectedIteration}
			{workspaceId}
			{render}
			flowId="root"
			{currentId}
			{showSystemLogs}
			{resolvedLogs}
			{select}
			{timelineMin}
			{timelineTotal}
			{timelineItems}
			{timelineNow}
		/>
	</div>
</div>
