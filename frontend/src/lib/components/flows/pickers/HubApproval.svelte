<script lang="ts">
	import { Badge } from '$lib/components/common'
	import { usesPublicHubCatalog } from '$lib/stores'

	let { compact = false }: { compact?: boolean } = $props()
</script>

{#if $usesPublicHubCatalog}
	<Badge
		color="subtle"
		class="p-0 text-secondary {compact ? 'text-2xs' : 'text-xs'}"
		title="The Windmill team reviewed and approved these steps for the Hub."
	>
		{#if !compact}
			<span class="hidden [@container(min-width:25rem)]:inline">
				Hub steps reviewed by the Windmill team
			</span>
		{/if}
		<span class={compact ? '' : '[@container(min-width:25rem)]:hidden'}>Reviewed by Windmill</span>
	</Badge>
{/if}
