<script lang="ts">
	import VirtualItem from '$lib/components/flows/map/VirtualItem.svelte'
	import NodeWrapper from './NodeWrapper.svelte'
	import type { ResultN } from '../../graphBuilder.svelte'
	import { getGraphContext } from '../../graphContext'
	import { getFlowRunStatusContext } from '../../flowRunStatus.svelte'
	import { getFlowTestSession } from '$lib/components/flows/testing/flowTestSession.svelte'
	import { currentFlowPreview } from '../../flowEndpointLabel'

	interface Props {
		data: ResultN['data']
		id: string
	}

	let { data, id }: Props = $props()

	const graph = getGraphContext()
	const { selectionManager } = graph
	const flowRunStatus = getFlowRunStatusContext()
	const session = getFlowTestSession()

	const resultValue = $derived(
		graph.showResultValues && (data.showJobStatus || graph.runView)
			? currentFlowPreview(flowRunStatus?.flowJob, data.editMode ? session : undefined)
			: undefined
	)
</script>

<NodeWrapper enableSourceHandle={false}>
	{#snippet children({ darkMode })}
		<VirtualItem
			id={'Result'}
			label="Flow result"
			outputPreview={resultValue}
			selectable={true}
			selected={selectionManager && selectionManager.isNodeSelected(id)}
			hideId={true}
			on:select={(e) => {
				setTimeout(() => data?.eventHandlers?.select(e.detail))
			}}
			nodeKind="result"
			editMode={data.editMode}
			job={flowRunStatus?.flowJob}
			showJobStatus={data.showJobStatus}
		/>
	{/snippet}
</NodeWrapper>
