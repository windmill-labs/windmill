<script lang="ts">
	import { page } from '$app/state'
	import AgentDetailPage from '$lib/components/flows/content/AgentDetailPage.svelte'
	import { workspaceStore } from '$lib/stores'
	import { linkedMessage } from '$lib/components/flows/conversations/flowChatProps'
</script>

<!-- Keyed: the route is reused across agents, and the page holds the form's args. -->
{#key `${$workspaceStore}:${page.params.path}`}
	<AgentDetailPage
		path={page.params.path ?? ''}
		workspace={$workspaceStore}
		openConversation={page.url.searchParams.get('conversation') ?? undefined}
		openMessage={linkedMessage(page.url)}
		openEvals={page.url.searchParams.get('evals') === 'true'}
	/>
{/key}
