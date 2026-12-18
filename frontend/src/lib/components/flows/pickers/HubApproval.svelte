<script lang="ts">
	import { Badge } from '$lib/components/common'
	import { usesPublicHubCatalog } from '$lib/stores'
	import { BadgeCheck } from 'lucide-svelte'

	let { compact = false }: { compact?: boolean } = $props()
</script>

{#if $usesPublicHubCatalog}
	<Badge
		color="subtle"
		class="p-0 text-xs text-secondary"
		title="Integration steps approved by Windmill"
	>
		<BadgeCheck size={14} class="text-green-600 dark:text-green-400" aria-hidden="true" />
		<span class:sr-only={compact}>Approved by Windmill</span>
	</Badge>
{/if}
