<script lang="ts">
	import { useSvelteFlow } from '@xyflow/svelte'
	import type { FlowModule, Job } from '$lib/gen'
	import { dfs } from '../flows/dfs'
	import FlowApprovalWaitingRow from '../runs/FlowApprovalWaitingRow.svelte'
	import { approvalWaits } from '../runs/approvalWaits'

	interface Props {
		job: Job
		suspendStatus: Record<string, { job: Job; prefix?: string }>
		isOwner: boolean
		onSelectStep: (stepId: string) => void
	}

	let { job, suspendStatus, isOwner, onSelectStep }: Props = $props()

	const { getInternalNode, getNodes, getZoom, setCenter } = useSvelteFlow()

	let panel: HTMLElement | undefined = $state()

	let waits = $derived(approvalWaits(job, suspendStatus))

	/** A step in a collapsed group has no node of its own: the group's stands for it. */
	function nodeShowing(stepId: string) {
		const holds = (modules: FlowModule[]) => dfs(modules, (m) => m.id).includes(stepId)
		const group = getNodes().find(
			(n) => n.type === 'collapsedGroup' && holds(n.data.modules as FlowModule[])
		)
		return getInternalNode(group?.id ?? stepId)
	}

	function showStep(stepId: string) {
		onSelectStep(stepId)
		const node = nodeShowing(stepId)
		if (!node) return
		const { x, y } = node.internals.positionAbsolute
		const zoom = getZoom()
		// Centred in what the panel leaves visible: a tall one covers the middle of the canvas.
		const covered = panel?.offsetParent ? panel.offsetParent.clientHeight - panel.offsetTop : 0
		setCenter(
			x + (node.measured.width ?? 0) / 2,
			y + (node.measured.height ?? 0) / 2 + covered / 2 / zoom,
			{ zoom, duration: 200 }
		)
	}
</script>

<!-- Docked to the canvas, not placed in the graph: among the nodes, the form is covered by a
     neighbouring branch, scales with the zoom and leaves the view with the step. -->
{#if waits.length > 0}
	<div
		bind:this={panel}
		class="absolute inset-x-2 bottom-14 z-10 mx-auto max-w-xl max-h-[60%] overflow-y-auto rounded-md border border-border-light bg-surface-tertiary shadow-lg [&>*:first-child]:border-t-0"
	>
		{#each waits as wait (`${wait.job.id}:${wait.module.id}`)}
			<FlowApprovalWaitingRow
				job={wait.job}
				module={wait.module}
				chainedId={wait.chainedId}
				graphStep={wait.graphStep}
				{isOwner}
				onSelectStep={() => showStep(wait.graphStep)}
			/>
		{/each}
	</div>
{/if}
