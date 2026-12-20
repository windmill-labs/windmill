<script lang="ts">
	import VirtualItem from '$lib/components/flows/map/VirtualItem.svelte'
	import NodeWrapper from './NodeWrapper.svelte'
	import AddBranchButton from './AddBranchButton.svelte'
	import type { NoBranchN } from '../../graphBuilder.svelte'
	import { getGraphContext } from '../../graphContext'
	interface Props {
		data: NoBranchN['data']
		id: string
	}

	let { data, id }: Props = $props()
	const graph = getGraphContext()
</script>

<NodeWrapper enableSourceHandle enableTargetHandle nodeId={id}>
	{#snippet children({ darkMode })}
		{#if graph.compactNodes}
			<VirtualItem
				connector
				label={data.label ?? 'No branches'}
				selectable
				selected={false}
				onInspect={() => setTimeout(() => data?.eventHandlers?.select(data.id))}
				trailing={data.insertable ? addBranch : undefined}
			/>
		{:else}
			<VirtualItem
				label={data.label ?? 'No branches'}
				id={data.id}
				hideId={true}
				selectable={true}
				selected={false}
				on:select={(e) => {
					setTimeout(() => data?.eventHandlers?.select(e.detail))
				}}
			/>
		{/if}
	{/snippet}
</NodeWrapper>

{#snippet addBranch()}
	<AddBranchButton onAdd={() => data.eventHandlers.newBranch(data.id)} />
{/snippet}
