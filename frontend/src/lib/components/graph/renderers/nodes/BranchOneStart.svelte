<script lang="ts">
	import BranchDeleteButton from './BranchDeleteButton.svelte'
	import AddBranchButton from './AddBranchButton.svelte'

	import VirtualItem from '$lib/components/flows/map/VirtualItem.svelte'
	import NodeWrapper from './NodeWrapper.svelte'
	import { CornerDownRight } from 'lucide-svelte'
	import type { BranchOneStartN } from '../../graphBuilder.svelte'
	import { getGraphContext } from '../../graphContext'
	import { computeBorderStatus } from '../utils'
	import { getFlowRunStatusContext } from '../../flowRunStatus.svelte'
	import { getFlowTestSession } from '$lib/components/flows/testing/flowTestSession.svelte'
	import { getContext } from 'svelte'
	import type { FlowEditorContext } from '$lib/components/flows/types'
	import { expressionView } from '$lib/components/flows/expressionView.svelte'
	import {
		branchExplanation,
		branchRule,
		otherwiseItemReason
	} from '$lib/components/flows/flowRunBranches'
	interface Props {
		data: BranchOneStartN['data']
		id: string
	}
	const graph = getGraphContext()

	let { data, id }: Props = $props()
	const flowRunStatus = getFlowRunStatusContext()
	const unset = $derived(data.insertable && data.preLabel === 'false')

	// branchIndex is -1 for the default branch and 0-based for explicit branches;
	// branchChosen is 0 for default and 1-based, hence the +1.
	let borderStatus = $derived(
		flowRunStatus?.stale?.has(data.id) || flowRunStatus?.keptSteps?.has(data.id)
			? undefined
			: computeBorderStatus(
					data.branchIndex + 1,
					'branchone',
					flowRunStatus?.getModuleState(data.id)
				)
	)

	const session = getFlowTestSession()
	const editor = getContext<FlowEditorContext | undefined>('FlowEditorContext')
	const rule = $derived(
		data.expression && !editor?.flowStore.val.value.preprocessor_module
			? branchRule(data.expression, editor?.flowStore.val.schema)
			: undefined
	)
	const showCode = $derived(!!data.expression && expressionView.val === 'javascript')
	const caption = $derived(showCode ? data.expression : rule)
	const draft = $derived(!session?.visibleRunId && !flowRunStatus?.traceRun)
	const hint = $derived(
		draft && !showCode ? session?.draftBranchHint(data.id, data.branchIndex + 1) : undefined
	)
	// Only a reason the recorded run proves, and never for a step the run kept from an earlier one.
	const explanation = $derived.by(() => {
		const job = flowRunStatus?.flowJob
		if (!borderStatus || !job || session?.keptSteps.has(data.id)) return
		return (
			branchExplanation(job, data.id, session?.inputSchemas.get(job.id)) ??
			otherwiseItemReason(
				data.otherwiseFor,
				flowRunStatus?.getModuleState(data.id)?.args?.iter?.value
			)
		)
	})
	// The label's button keeps the click from the graph, so it selects its node itself: the
	// node's selection is what opens the branch's condition.
	function inspect() {
		setTimeout(() => {
			data?.eventHandlers?.select(data.id)
			graph.selectionManager?.selectId(graph.runView ? data.id : id)
		})
	}
</script>

<NodeWrapper nodeId={id} wrapperClass="group/branch">
	{#snippet children({ darkMode })}
		{#if graph.compactNodes}
			<VirtualItem
				connector
				label={unset
					? 'Set a condition'
					: data.preLabel
						? (caption ?? `Condition ${data.branchIndex + 1}`)
						: data.label}
				labelIsCode={!unset && !!data.preLabel && showCode}
				detail={explanation ?? hint ?? (draft && !data.preLabel ? caption : undefined)}
				taken={!!borderStatus}
				selectable
				selected={graph.selectionManager?.isNodeSelected(id)}
				onInspect={inspect}
				trailing={data.insertable && data.lastBranch ? addBranch : undefined}
			/>
		{:else}
			<VirtualItem
				label={unset ? 'Set a condition' : data.label}
				preLabel={unset ? undefined : data.preLabel}
				selectable
				selected={graph.selectionManager?.isNodeSelected(id)}
				borderState={borderStatus}
				on:select={() => {
					setTimeout(() => data?.eventHandlers?.select(data.id))
				}}
			/>
			{#if borderStatus}
				<span
					class="absolute bottom-full right-2 flex items-center gap-1 text-2xs font-medium text-secondary"
					title="This run took {data.label}"><CornerDownRight size={11} />Taken</span
				>
			{/if}
		{/if}
		{#if data.insertable && data.branchIndex >= 0}
			<BranchDeleteButton {data} index={data.branchIndex + 1} />
		{/if}
	{/snippet}
</NodeWrapper>

{#snippet addBranch()}
	<AddBranchButton onAdd={() => data.eventHandlers.newBranch(data.id)} />
{/snippet}
