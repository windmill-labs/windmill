<script lang="ts">
	import Popover from '$lib/components/Popover.svelte'
	import { Badge } from '$lib/components/common'
	import type { ToolsetEntry } from './toolsets.svelte'

	let { tools }: { tools: ToolsetEntry[] | undefined } = $props()
</script>

<div class="flex flex-col gap-1">
	<span class="text-2xs text-secondary">
		{tools ? `${tools.length} tools. Hover one for what it does.` : 'Loading tools…'}
	</span>
	<div class="flex flex-wrap gap-1">
		{#each tools ?? [] as tool (tool.name)}
			<Popover notClickable>
				{#snippet text()}
					<div class="text-xs max-w-md">{tool.description}</div>
				{/snippet}
				<Badge rounded small color="gray">{tool.name}</Badge>
			</Popover>
		{/each}
	</div>
</div>
