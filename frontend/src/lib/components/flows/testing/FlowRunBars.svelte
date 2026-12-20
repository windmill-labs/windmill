<script lang="ts">
	import { getContext } from 'svelte'
	import FlowApprovals from '$lib/components/runs/FlowApprovals.svelte'
	import type { FlowEditorContext } from '../types'
	import { getFlowTestSession } from './flowTestSession.svelte'

	const session = getFlowTestSession()
	const { selectionManager } = getContext<FlowEditorContext>('FlowEditorContext')
	const job = $derived(session?.job)
</script>

{#if session && job?.type === 'QueuedJob'}
	<FlowApprovals
		waitingOnly
		{job}
		isOwner={session.isOwner}
		suspendStatus={session.suspendStatus}
		onSelectStep={(id) => session.openRunStep(id, selectionManager)}
	/>
{/if}
