<script lang="ts">
	import GitActivityPage from '$lib/components/gitModel/GitActivityPage.svelte'
	import { workspaceStore } from '$lib/stores'
</script>

{#if $workspaceStore}
	{#key $workspaceStore}
		<GitActivityPage workspace={$workspaceStore} />
	{/key}
{/if}
