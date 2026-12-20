<script lang="ts">
	import Button from '$lib/components/common/button/Button.svelte'
	import { X } from 'lucide-svelte'
	import { getContext, onMount } from 'svelte'
	import type { FlowEditorContext, FlowPanelDetachContext } from '../types'
	import FlowPanelPlacementPicker from './FlowPanelPlacementPicker.svelte'
	import { getFlowTestSession } from '../testing/flowTestSession.svelte'
	import { leaveViewedRun } from '../testing/ViewedRunBar.svelte'

	const panelDetach = getContext<FlowPanelDetachContext | undefined>('flowPanelDetach')
	const editor = getContext<FlowEditorContext | undefined>('FlowEditorContext')
	const session = getFlowTestSession()
	let historyHost: HTMLDivElement | undefined = $state()

	// The detached modal draws no header of its own, so the header this sits in carries its
	// chrome too. onMount, not $effect: claim() increments (reads+writes) the claim count,
	// and a tracking effect would re-run on its own write.
	onMount(() => panelDetach?.claim(historyHost))
</script>

{#if session}
	<div class="shrink-0 empty:hidden" bind:this={historyHost}></div>
	<!-- Next to Run history, where the run was opened. -->
	{#if session.viewing && editor}
		{@const { selectionManager, flowStore } = editor}
		<Button
			variant="subtle"
			unifiedSize="sm"
			iconOnly
			wrapperClasses="shrink-0"
			startIcon={{ icon: X }}
			title="Close this run"
			aria-label="Close this run"
			onClick={() => leaveViewedRun(session, selectionManager, flowStore)}
		/>
	{/if}
{:else}
	<div class="ml-2 flex shrink-0 items-center">
		<FlowPanelPlacementPicker variant="header" />
	</div>
	{#if panelDetach?.modalOpen()}
		<Button
			unifiedSize="sm"
			variant="subtle"
			iconOnly
			wrapperClasses="shrink-0"
			startIcon={{ icon: X }}
			title="Close"
			onClick={() => panelDetach.close()}
		/>
	{/if}
{/if}
