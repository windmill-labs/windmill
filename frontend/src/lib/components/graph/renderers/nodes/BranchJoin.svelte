<script lang="ts">
	import type { FlowModule } from '$lib/gen'
	import InspectStep from '$lib/components/flows/testing/InspectStep.svelte'
	import { getFlowTestSession } from '$lib/components/flows/testing/flowTestSession.svelte'
	import { Button } from '$lib/components/common'
	import { getFlowRunStatusContext } from '../../flowRunStatus.svelte'
	import { reachedJoin } from '../edges/edgeRunClass'
	import { NODE } from '../../util'

	interface Props {
		label: string
		branch: FlowModule
		selected: boolean
		onSelect: () => void
	}

	let { label, branch, selected, onSelect }: Props = $props()
	const status = getFlowRunStatusContext()
	const session = getFlowTestSession()
	const state = $derived(session?.moduleStates[branch.id])
	const inspect = $derived(
		session?.job && !state?.skipped && (state?.type === 'Success' || state?.type === 'Failure')
	)
	const action = $derived(session && !inspect ? 'View branches' : label)
</script>

<!-- The box keeps the layout's node size so the edges meet this line. They end at the handles,
     which overhang the box by about 2.5px, so the line overhangs it too. -->
<div
	class="relative flex items-center justify-center"
	style="width: {NODE.width}px; height: {NODE.height}px;"
>
	<div
		aria-hidden="true"
		class="pointer-events-none absolute -inset-y-[3px] left-1/2 -translate-x-1/2 {reachedJoin(
			status,
			branch.id
		)
			? 'w-0.5 bg-current text-secondary opacity-80'
			: 'branch-join-line'}"
	></div>
	{#if inspect}
		<InspectStep mod={branch} join={dot} joinLabel={label} />
	{:else}
		<Button
			variant="subtle"
			iconOnly
			unifiedSize="xs"
			title={action}
			aria-label={action}
			{selected}
			wrapperClasses="relative self-center"
			btnClasses="group !p-0 !w-6 !h-6 !bg-transparent rounded-full justify-center"
			propagateEvent
			onClick={(e) => {
				// a pointer click bubbles to the graph node, which selects it; keyboard presses do not
				if (e instanceof MouseEvent && e.detail > 0) return
				onSelect()
			}}
		>
			{@render dot()}
		</Button>
	{/if}
</div>

{#snippet dot()}
	<span
		class="branch-join-dot block w-2 h-2 rounded-full bg-surface opacity-0 transition-opacity group-hover:opacity-100 group-focus-visible:opacity-100"
		class:opacity-100={selected}
	></span>
{/snippet}

<style>
	.branch-join-line {
		width: 1px;
		background: var(--xy-edge-stroke, var(--xy-edge-stroke-default));
	}
	.branch-join-dot {
		border: 1px solid var(--xy-edge-stroke-selected, var(--xy-edge-stroke-selected-default));
	}
</style>
