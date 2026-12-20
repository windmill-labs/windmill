<!--
@component
The flow a run opened from Run history ran, drawn read-only with that run's results. The steps the
draft changed or dropped since carry the colors of a deploy review.
-->
<script lang="ts">
	import { getContext } from 'svelte'
	import FlowGraphV2 from '$lib/components/graph/FlowGraphV2.svelte'
	import type { ModuleActionInfo } from '../flowDiff'
	import { collectAllFlowModuleIds } from '../flowTree'
	import type { FlowEditorContext } from '../types'
	import { getFlowTestSession } from './flowTestSession.svelte'

	let { workspace }: { workspace: string | undefined } = $props()

	const session = getFlowTestSession()
	const { flowStore, selectionManager } = getContext<FlowEditorContext>('FlowEditorContext')
	const job = $derived(session?.job)
	const ran = $derived(job?.raw_flow)
	let height = $state(0)

	// Always an object: the graph keeps the last actions it was given until it gets others.
	const moduleActions = $derived.by(() => {
		const actions: Record<string, ModuleActionInfo> = {}
		const changed = session?.editedSteps?.changed
		if (!changed?.size) return actions
		const current = new Set(collectAllFlowModuleIds(flowStore.val.value))
		for (const id of changed) {
			actions[id] = { action: current.has(id) ? 'modified' : 'removed', pending: false }
		}
		return actions
	})
</script>

<div class="h-full bg-surface-secondary" bind:clientHeight={height}>
	{#if session && job && ran && height}
		{#key job.id}
			<FlowGraphV2
				{selectionManager}
				triggerNode
				scroll
				controlsPosition="bottom"
				readOnlyCanvas
				minHeight={height}
				maxHeight={height}
				flowModuleStates={session.moduleStates}
				inspectedJob={job}
				keptSteps={session.keptSteps}
				runDone={job.type === 'CompletedJob'}
				onSelectedIteration={session.selectIteration}
				earlyStop={ran.skip_expr !== undefined}
				cache={ran.cache_ttl !== undefined}
				modules={ran.modules ?? []}
				linkedToolsPath={`job:${job.id}`}
				notes={ran.notes ?? []}
				groups={ran.groups}
				failureModule={ran.failure_module}
				preprocessorModule={ran.preprocessor_module}
				{moduleActions}
				allowSimplifiedPoll={false}
				{workspace}
			/>
		{/key}
	{/if}
</div>
