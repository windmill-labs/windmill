<script lang="ts">
	import { MeltButton } from '$lib/components/meltComponents'
	import { ChevronDown, ListFilter, Lock } from 'lucide-svelte'
	import { Button } from '$lib/components/common'
	import RunItemMenu from '../RunItemMenu.svelte'
	import type { OnSelectedIteration } from '$lib/components/graph/graphBuilder.svelte'
	import { getFlowRunStatusContext } from '$lib/components/graph/flowRunStatus.svelte'
	import { getContext } from 'svelte'
	import type { FlowStatusViewerContext } from '$lib/components/graph'
	import { logIterationLabel } from '../iterationLabelTelemetry'
	import { getFlowTestSession } from '../testing/flowTestSession.svelte'

	interface Props {
		id: string
		moduleId: string
		keptSteps?: ReadonlySet<string>
		flowJobs: string[] | undefined
		flowJobsSuccess: (boolean | undefined)[] | undefined
		flowJobsLabels?: (string | null)[] | undefined
		selected: number
		selectedManually: boolean | undefined
		onSelectedIteration?: OnSelectedIteration
		showIcon?: boolean
		positionText?: string
		member?: { label: string; scope: 'Iteration' | 'Branch' }
	}

	let {
		id,
		flowJobs,
		flowJobsSuccess,
		flowJobsLabels,
		selected,
		selectedManually,
		onSelectedIteration,
		moduleId,
		keptSteps,
		positionText,
		member,
		showIcon = true
	}: Props = $props()

	const unit = $derived(member?.scope ?? 'Iteration')
	const plural = $derived(unit === 'Branch' ? 'branches' : 'iterations')
	const session = getFlowTestSession()
	const graph = getFlowRunStatusContext()
	const viewer = getContext<FlowStatusViewerContext | undefined>('FlowStatusViewer')
	const allKept = $derived((keptSteps ?? graph?.keptSteps ?? session?.keptSteps)?.has(moduleId))
	const keptJobs = $derived((viewer?.resumed() ?? session?.resumed)?.kept)
	const selectedIndex = $derived(selected === -1 ? (flowJobs?.length ?? 0) - 1 : selected)

	function status(id: string, index: number) {
		if (allKept || keptJobs?.has(id)) return 'Kept'
		const success = flowJobsSuccess?.[index]
		return success == null ? 'Pending' : success ? 'Succeeded' : 'Failed'
	}

	const selectedStatus = $derived.by(() => {
		const id = flowJobs?.[selectedIndex]
		if (!positionText || !id) return
		const current = status(id, selectedIndex)
		const job = graph?.flowJob
		const failedRun = job?.type === 'CompletedJob' && !job.success && !job.canceled
		if (
			current === 'Kept' ||
			flowJobsSuccess?.includes(false) ||
			(failedRun && current === 'Succeeded')
		)
			return current
	})

	function entries() {
		return (
			flowJobs?.map((id, index) => ({
				id,
				label: flowJobsLabels?.[index],
				status: status(id, index)
			})) ?? []
		)
	}

	function onChoose(id: string, index: number, query: string) {
		if (unit === 'Iteration' && query && !/^#?\d+$/.test(query) && flowJobsLabels?.some(Boolean))
			logIterationLabel('searched')
		onSelectedIteration?.({ index, id, manuallySet: true, moduleId })
	}
</script>

{#if selectedManually && flowJobsSuccess?.some((x) => x == undefined || x == null)}
	<Button
		variant="subtle"
		unifiedSize="2xs"
		iconOnly
		startIcon={{ icon: Lock }}
		title={`Follow new ${plural} automatically`}
		wrapperClasses={positionText || member ? '' : 'absolute top-1.5 right-12'}
		onClick={() => onSelectedIteration?.({ manuallySet: false, moduleId })}
	/>
{/if}

<RunItemMenu {unit} count={flowJobs?.length ?? 0} {entries} {selectedIndex} {onChoose}>
	{#snippet trigger(builder)}
		<MeltButton
			title={member?.label || flowJobsLabels?.[selectedIndex] || 'Pick an iteration'}
			id={`flow-editor-iteration-picker-${id}`}
			type="button"
			class={member
				? 'flex min-w-0 max-w-full items-center gap-1 rounded-md px-1 py-1 text-xs font-medium text-emphasis hover:bg-surface-hover focus-visible:ring-2 focus-visible:ring-accent'
				: positionText
					? 'inline-flex min-w-0 items-center gap-1 rounded-md border bg-surface-tertiary px-2 py-1 text-xs text-primary hover:bg-surface-hover focus-visible:ring-2 focus-visible:ring-accent'
					: 'flex h-6 min-w-10 items-center justify-center gap-1 rounded-md border bg-surface-tertiary px-1 text-xs font-medium text-primary hover:bg-surface-hover focus-visible:ring-2 focus-visible:ring-accent'}
			meltElement={builder}
		>
			<span class="sr-only">Choose {unit.toLowerCase()}, viewing </span>
			{#if member}
				<span class="min-w-0 truncate">{member.label}</span>
				<ChevronDown size={16} class="shrink-0" />
			{:else}
				{#if positionText && flowJobsLabels?.[selectedIndex]}
					<span class="max-w-28 truncate font-medium text-primary"
						>{flowJobsLabels[selectedIndex]}</span
					>
				{/if}
				<span>
					#{selectedIndex < 0 ? '?' : selectedIndex + 1}{positionText ? ` ${positionText}` : ''}
				</span>
				{#if positionText}
					<ChevronDown size={16} class="shrink-0" />
				{:else if showIcon}
					<ListFilter size={15} />
				{/if}
			{/if}
			{#if selectedStatus}<span class="sr-only">{selectedStatus}</span>{/if}
		</MeltButton>
	{/snippet}
</RunItemMenu>
{#if selectedStatus}
	<span class="text-xs text-primary" aria-hidden="true">{selectedStatus}</span>
{/if}
