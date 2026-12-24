<script lang="ts">
	import { page } from '$app/state'
	import ReviewPage from '$lib/components/gitModel/ReviewPage.svelte'
	import { workspaceStore } from '$lib/stores'

	// `?fork=` opens a fork's review from live without switching to the fork: an admin of live
	// merges a review without being a member of its fork.
	const forkParam = $derived(page.url.searchParams.get('fork') ?? undefined)
	const target = $derived(forkParam ?? $workspaceStore)
</script>

{#if target}
	{#key target}
		<ReviewPage workspace={target} />
	{/key}
{/if}
