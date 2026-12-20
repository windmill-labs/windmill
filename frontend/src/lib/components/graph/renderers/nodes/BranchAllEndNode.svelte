<script lang="ts">
	import VirtualItem from '$lib/components/flows/map/VirtualItem.svelte'
	import NodeWrapper from './NodeWrapper.svelte'
	import BranchJoin from './BranchJoin.svelte'
	import type { BranchAllEndN } from '../../graphBuilder.svelte'
	import { getGraphContext } from '../../graphContext'
	interface Props {
		data: BranchAllEndN['data']
		id: string
	}

	let { data, id }: Props = $props()

	const graph = getGraphContext()
	const { selectionManager } = graph
</script>

<NodeWrapper enableSourceHandle enableTargetHandle nodeId={id}>
	{#snippet children({ darkMode })}
		{#if graph.compactNodes}
			<BranchJoin
				branch={data.branch}
				label="Results from all branches"
				selected={selectionManager?.isNodeSelected(id) ?? false}
				onSelect={() => data?.eventHandlers?.select(data.id)}
			/>
		{:else}
			<VirtualItem
				label="Results from all branches"
				id={data.id}
				selectable={true}
				selected={selectionManager && selectionManager.isNodeSelected(id)}
				on:select={(e) => {
					data?.eventHandlers?.select(e.detail)
				}}
			/>
		{/if}
	{/snippet}
</NodeWrapper>
