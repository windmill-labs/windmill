<script lang="ts">
	import FlowSketch from './FlowSketch.svelte'
	import type { SketchSource } from './sketchSource'

	let { load, title, caption }: { load: SketchSource; title: string; caption: string } = $props()
</script>

<div class="flex w-96 max-w-full flex-col gap-3 text-left" data-flow-preview>
	<span class="text-xs font-semibold text-emphasis break-words">{title}</span>
	{#await load()}
		<span class="text-xs text-secondary">Loading flow…</span>
	{:then sketch}
		<span class="-mt-2 break-words text-2xs text-secondary"
			>{caption}{#if sketch?.outcome}{' · '}{sketch.outcome}{/if}{#if sketch?.count && !sketch.failure}{' · '}{sketch.count}
				{sketch.count === 1 ? 'step' : 'steps'}{/if}</span
		>
		{#if sketch?.steps.length}
			{#if sketch.failure}
				<span class="text-xs text-red-600 dark:text-red-400">Failed at {sketch.failure}</span>
			{/if}
			<div class="flex flex-col gap-2 rounded-md bg-surface-secondary p-3 max-sm:p-2">
				<FlowSketch {sketch} />
			</div>
		{:else}
			<span class="text-xs text-secondary"
				>{sketch ? 'No steps yet' : 'Flow preview unavailable'}</span
			>
		{/if}
	{/await}
</div>
