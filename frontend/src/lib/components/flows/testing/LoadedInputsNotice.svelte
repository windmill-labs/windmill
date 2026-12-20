<!--
@component
Above the flow's input form: what loading a run's inputs into it changed, with a way back.
-->
<script lang="ts">
	import { Alert } from '$lib/components/common'
	import { getFlowTestSession } from './flowTestSession.svelte'

	let { class: className = '' }: { class?: string } = $props()

	const session = getFlowTestSession()
	const notice = $derived(session?.shownInputNotice)
</script>

{#if notice}
	<Alert
		type="warning"
		size="xs"
		title={notice.title}
		class={className}
		actions={[{ label: 'Undo', onClick: notice.undo }]}
	>
		{#each notice.changes as change (change)}
			<p>{change}.</p>
		{/each}
	</Alert>
{/if}
