<script lang="ts">
	import { Trash2 } from 'lucide-svelte'
	import { Button } from '$lib/components/common'
	import type { BranchAllStartN, BranchOneStartN } from '../../graphBuilder.svelte'
	import { getGraphContext } from '../../graphContext'

	let {
		data,
		index
	}: {
		data: BranchAllStartN['data'] | BranchOneStartN['data']
		index: number
	} = $props()
	const graph = getGraphContext()
</script>

<Button
	variant="subtle"
	destructive
	unifiedSize="xs"
	iconOnly
	btnClasses="nokey nodrag nopan"
	onkeydown={(event: KeyboardEvent) => {
		if (event.key === 'Enter' || event.key === ' ') event.stopPropagation()
	}}
	startIcon={{ icon: Trash2 }}
	wrapperClasses="absolute z-50 top-1 -translate-y-full bg-surface shadow-sm pointer-events-none opacity-0 group-hover/branch:pointer-events-auto group-hover/branch:opacity-100 group-focus-within/branch:pointer-events-auto group-focus-within/branch:opacity-100 group-has-[[data-add-branch]:hover]/branch:pointer-events-none group-has-[[data-add-branch]:hover]/branch:opacity-0 {graph.branchWidth
		? 'left-4'
		: '-right-1'}"
	title="Delete branch {data.label || data.branchIndex + 1}"
	on:pointerdown={(event) => event.stopPropagation()}
	onClick={() => data.eventHandlers.deleteBranch({ id: data.id, index })}
/>
