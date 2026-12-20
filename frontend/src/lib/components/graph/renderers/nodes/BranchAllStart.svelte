<script lang="ts">
	import BranchDeleteButton from './BranchDeleteButton.svelte'
	import AddBranchButton from './AddBranchButton.svelte'

	import VirtualItem from '$lib/components/flows/map/VirtualItem.svelte'
	import NodeWrapper from './NodeWrapper.svelte'
	import type { BranchAllStartN } from '../../graphBuilder.svelte'
	import { getGraphContext } from '../../graphContext'
	import { computeBorderStatus } from '../utils'
	import { getFlowRunStatusContext } from '../../flowRunStatus.svelte'
	interface Props {
		data: BranchAllStartN['data']
		id: string
	}

	let { data, id }: Props = $props()
	const flowRunStatus = getFlowRunStatusContext()

	const graph = getGraphContext()

	function inspect() {
		const index = data.branchIndex
		const jobId = graph.runView && flowRunStatus?.getModuleState(data.id)?.flow_jobs?.[index]
		if (jobId) {
			data.eventHandlers.selectedIteration({
				id: jobId,
				index,
				moduleId: data.id,
				manuallySet: true
			})
		}
		data.eventHandlers.select(data.id)
		graph.selectionManager?.selectId(graph.runView ? data.id : id)
	}

	let borderStatus = $derived(
		flowRunStatus?.stale?.has(data.id) || flowRunStatus?.keptSteps?.has(data.id)
			? undefined
			: computeBorderStatus(data.branchIndex, 'branchall', flowRunStatus?.getModuleState(data.id))
	)
</script>

<NodeWrapper nodeId={id} wrapperClass="group/branch">
	{#snippet children({ darkMode })}
		{#if graph.compactNodes}
			<VirtualItem
				connector
				label={data.label}
				selectable
				selected={graph.selectionManager?.isNodeSelected(id)}
				onInspect={() => setTimeout(inspect)}
				trailing={data.insertable && data.lastBranch ? addBranch : undefined}
			/>
		{:else}
			<VirtualItem
				label={data.label}
				selectable
				selected={graph.selectionManager?.isNodeSelected(id)}
				borderState={borderStatus}
				on:select={() => {
					setTimeout(() => data.eventHandlers.select(data.id))
				}}
				on:insert={(e) => {
					setTimeout(() => data.eventHandlers.insert(e.detail))
				}}
			/>
		{/if}
		{#if data.insertable}
			<BranchDeleteButton {data} index={data.branchIndex} />
		{/if}
	{/snippet}
</NodeWrapper>

{#snippet addBranch()}
	<AddBranchButton onAdd={() => data.eventHandlers.newBranch(data.id)} />
{/snippet}
