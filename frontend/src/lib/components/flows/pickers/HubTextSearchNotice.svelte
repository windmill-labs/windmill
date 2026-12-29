<script lang="ts">
	import Tooltip from '$lib/components/meltComponents/Tooltip.svelte'
	import { hubSearchByText } from '$lib/hubSearchMode'
	import { Info } from 'lucide-svelte'

	let { class: className = '' }: { class?: string } = $props()
</script>

{#if $hubSearchByText}
	<div class="flex items-center gap-1 text-xs text-hint {className}">
		Basic keyword search
		<Tooltip
			documentationLink="https://www.windmill.dev/docs/core_concepts/private_hub#hub-scripts-search-and-embeddings"
		>
			<Info size={12} aria-label="About keyword search" />
			{#snippet text()}
				Results may be less relevant. This instance has no embeddings for its Hub scripts, so search
				only matches words in their integration, summary and description.
			{/snippet}
		</Tooltip>
	</div>
{/if}
