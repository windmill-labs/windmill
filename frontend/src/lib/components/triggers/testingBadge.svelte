<script lang="ts">
	import { FlaskConical } from 'lucide-svelte'
	import { Tooltip } from '$lib/components/meltComponents'
</script>

<Tooltip>
	<FlaskConical size={14} class="text-primary inline-block" />
	{#snippet text()}
		<span>Test trigger uses this setting too</span>
	{/snippet}
</Tooltip>
