<!--
@component
A step of the run on screen, as it ran: its inputs, result and logs, read-only.
-->
<script lang="ts">
	import type { Snippet } from 'svelte'
	import FlowCard from '../common/FlowCard.svelte'
	import FlowModuleIcon from '../FlowModuleIcon.svelte'
	import { findModuleInFlow } from '../flowTree'
	import { getFlowTestSession } from './flowTestSession.svelte'
	import StepResultPanel from './StepResultPanel.svelte'

	let {
		stepId,
		noEditor = false,
		definition
	}: {
		stepId: string
		noEditor?: boolean
		/** Under the run's result: the step as it is defined. */
		definition?: Snippet
	} = $props()

	const session = getFlowTestSession()
	const mod = $derived.by(() => {
		const ran = session?.job?.raw_flow
		return ran ? findModuleInFlow(ran, stepId) : undefined
	})
</script>

{#if session && mod}
	<FlowCard {noEditor}>
		<!-- With its icon, as the editor's step header and the graph's node: a step, not the flow. -->
		{#snippet header()}
			<div class="mr-auto flex min-w-0 items-center gap-2 pr-2">
				<span class="mx-0.5 flex shrink-0 items-center"
					><FlowModuleIcon module={mod} size={20} /></span
				>
				<span class="truncate text-sm font-semibold text-emphasis">{mod.summary || stepId}</span>
			</div>
		{/snippet}
		<div class="px-4 py-2">
			<StepResultPanel
				{mod}
				ran={session.moduleStates[stepId]}
				workspace={session.workspace}
				inspection
				canTest={false}
			/>
		</div>
		{#if definition}
			<div class="border-t px-2 pb-2">
				{@render definition()}
			</div>
		{/if}
	</FlowCard>
{/if}
