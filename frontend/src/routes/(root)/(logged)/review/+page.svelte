<script lang="ts">
	import ReviewPage from '$lib/components/gitModel/ReviewPage.svelte'
	import { workspaceStore } from '$lib/stores'
</script>

{#if $workspaceStore}
	{#key $workspaceStore}
		<ReviewPage workspace={$workspaceStore} />
	{/key}
{/if}
