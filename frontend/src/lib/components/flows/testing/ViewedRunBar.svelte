<!--
@component
On the flow graph while a run opened from Run history is on screen: which run it is, that it is
read-only, and the way back to editing. Drawn like the graph's zoom controls.
-->
<script lang="ts" module>
	import type { OpenFlow } from '$lib/gen'
	import type { StateStore } from '$lib/utils'
	import {
		FLOW_OVERVIEW_ID,
		type SelectionManager
	} from '$lib/components/graph/selectionUtils.svelte'
	import { findModuleInFlow } from '../flowTree'
	import type { FlowTestSession } from './flowTestSession.svelte'

	/** Leaves the run opened from Run history: the steps get their own results back. */
	export function leaveViewedRun(
		session: FlowTestSession,
		selectionManager: SelectionManager,
		flowStore: StateStore<OpenFlow>
	) {
		// A step the flow dropped since the run has no panel once the run is closed.
		const id = selectionManager.getSelectedId()
		const ran = session.job?.raw_flow
		const ranStep = !!id && !!ran && !!findModuleInFlow(ran, id)
		session.stopViewing()
		if (ranStep && !findModuleInFlow(flowStore.val.value, id)) {
			selectionManager.selectId(FLOW_OVERVIEW_ID, { openPanel: true })
		}
	}
</script>

<script lang="ts">
	import { getContext } from 'svelte'
	import { History } from 'lucide-svelte'
	import { Button } from '$lib/components/common'
	import type { FlowEditorContext } from '../types'
	import { getFlowTestSession } from './flowTestSession.svelte'
	import { runLabel } from './runLabel'

	const session = getFlowTestSession()
	const { flowStore, selectionManager } = getContext<FlowEditorContext>('FlowEditorContext')
	const job = $derived(session?.job)
	// The run's graph marks the steps changed since; say so only when it marks some.
	const marked = $derived(!!session?.editedSteps?.changed.size)
</script>

{#if session?.viewing}
	<div
		class="flex h-[30px] min-w-0 items-center overflow-hidden rounded-md border border-border-light bg-surface text-xs"
		role="status"
	>
		<History size={14} class="ml-2 shrink-0 text-accent" />
		<p class="min-w-0 truncate px-2 text-emphasis">
			<span class="font-semibold">Run of {job ? runLabel(job) : '…'}</span>
			<span class="text-secondary"
				>· Read-only, as it ran{marked ? '. Edits since are marked.' : ''}</span
			>
		</p>
		<Button
			variant="subtle"
			unifiedSize="sm"
			wrapperClasses="h-full shrink-0"
			btnClasses="h-full rounded-none border-l border-border-light"
			onClick={() => leaveViewedRun(session, selectionManager, flowStore)}
		>
			Back to editing
		</Button>
	</div>
{/if}
