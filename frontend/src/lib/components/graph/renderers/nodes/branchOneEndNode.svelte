<script lang="ts">
	import VirtualItem from '$lib/components/flows/map/VirtualItem.svelte'
	import NodeWrapper from './NodeWrapper.svelte'
	import BranchJoin from './BranchJoin.svelte'
	import type { BranchOneEndN } from '../../graphBuilder.svelte'
	import { getGraphContext } from '../../graphContext'
	interface Props {
		data: BranchOneEndN['data']
		id: string
	}

	const graph = getGraphContext()
	const { selectionManager } = graph

	let { data, id }: Props = $props()
</script>

<NodeWrapper nodeId={id}>
	{#snippet children({ darkMode })}
		{#if graph.compactNodes}
			<BranchJoin
				branch={data.branch}
				label="Branch result"
				selected={selectionManager?.isNodeSelected(id) ?? false}
				onSelect={() => data?.eventHandlers?.select(data.id)}
			/>
		{:else}
			<VirtualItem
				label="Branch result"
				id={data.id}
				selectable={true}
				selected={selectionManager?.isNodeSelected(id)}
				on:select={(e) => {
					setTimeout(() => data?.eventHandlers?.select(e.detail))
				}}
			/>
		{/if}
	{/snippet}
</NodeWrapper>
