<script lang="ts">
	import InsertModulePopover from '$lib/components/flows/map/InsertModulePopover.svelte'
	import {
		getBezierPath,
		BaseEdge,
		type EdgeProps,
		EdgeLabel,
		useSvelteFlow,
		type Node
	} from '@xyflow/svelte'
	import { CircleDot, Hourglass } from 'lucide-svelte'
	import type { GraphEventHandlers, NodeLayout } from '../../graphBuilder.svelte'
	import { getStraightLinePath } from '../utils'
	import { twMerge } from 'tailwind-merge'
	import FlowStatusWaitingForEvents from '$lib/components/FlowStatusWaitingForEvents.svelte'
	import type { Job } from '$lib/gen'
	import InsertModuleButton from '$lib/components/flows/map/InsertModuleButton.svelte'
	import { getGraphContext } from '../../graphContext'
	import { NODE } from '../../util'
	import { getFlowRunStatusContext } from '../../flowRunStatus.svelte'
	import { GROUP_TOP_PADDING } from '$lib/components/graph/compoundLayout'
	import { edgeRunClass } from './edgeRunClass'
	import { getFlowTestSession } from '$lib/components/flows/testing/flowTestSession.svelte'
	import { getContext } from 'svelte'
	import type { FlowEditorContext } from '$lib/components/flows/types'

	const graph = getGraphContext()
	const { getNode } = useSvelteFlow<Node & NodeLayout>()
	const { useDataflow, moveManager } = graph
	const flowRunStatus = getFlowRunStatusContext()
	const testSession = getFlowTestSession()
	const start = getContext<FlowEditorContext | undefined>('FlowEditorContext')?.start
	let picker: InsertModulePopover | undefined = $state()

	let {
		id,
		source,
		target,
		sourceX,
		sourceY,
		sourcePosition,
		targetX,
		targetY,
		targetPosition,
		markerEnd,
		// style,
		data
	}: EdgeProps & {
		data: {
			insertable: boolean
			sourceId: string
			branch: { rootId: string; branch: number } | undefined
			targetId: string
			eventHandlers: GraphEventHandlers
			index: number
			enableTrigger: boolean
			disableAi: boolean
			disableMoveIds: string[]
			isOwner: boolean
			steps?: string[]
			bypassed?: true | 'replaced'
		}
	} = $props()

	const firstStep = $derived(!!start && source === 'Input' && target === 'Result')
	function stepName(id: string, summary?: string) {
		return summary ? `${summary} (${id})` : id
	}
	function groupName(groupId: string) {
		const head = getNode(`group:${groupId}`) ?? getNode(`collapsed-group:${groupId}`)
		const summary =
			head?.type === 'groupHead' || head?.type === 'collapsedGroup' ? head.data.summary : undefined
		return summary ? `the ${summary} group` : 'the group'
	}

	const insertLocation = $derived.by(() => {
		const next = getNode(target)
		const previous = getNode(source)
		if (next?.type === 'module') return `before ${stepName(target, next.data.module.summary)}`
		if (previous?.type === 'module')
			return `after ${stepName(source, previous.data.module.summary)}`
		if (next?.type === 'groupHead' || next?.type === 'collapsedGroup')
			return `before ${groupName(next.data.groupId)}`
		if (previous?.type === 'groupEnd' || previous?.type === 'collapsedGroup')
			return `after ${groupName(previous.data.groupId)}`
		if (previous?.type === 'branchOneStart' || previous?.type === 'branchAllStart')
			return `to ${previous.data.label}`
		return target === 'Result' ? 'before Result' : `between ${source} and ${target}`
	})
	const branchWidth = $derived(
		graph.branchWidth && Math.abs(sourceX) > graph.branchWidth / 2 ? graph.branchWidth : undefined
	)

	function registerFirstPicker() {
		if (!start || !firstStep) return
		const open = () => picker?.open()
		start.openPicker = open
		return () => {
			if (start.openPicker === open) start.openPicker = undefined
		}
	}

	// Derive group boundary from source/target node IDs
	let groupBoundary: 'top' | 'bottom' | undefined = $derived.by(() => {
		if (source.startsWith('group:') && !source.endsWith('-end')) return 'top'
		if (target.startsWith('group:') && target.endsWith('-end')) return 'bottom'
		return undefined
	})

	// At a join, bend below the last sibling so a short branch cannot cross its card.
	const bendHeight = $derived(graph.compactNodes ? NODE.gap.compactVertical : 100)
	let [edgePath] = $derived(
		getBezierPath({
			sourceX,
			sourceY: Math.max(sourceY, targetY - bendHeight),
			sourcePosition,
			targetX,
			targetY,
			targetPosition,
			curvature: 0.25
		})
	)

	let completeEdge = $derived(
		targetY - sourceY > bendHeight
			? `${edgePath} ${getStraightLinePath({ sourceX, sourceY, targetY }, bendHeight)}`
			: edgePath
	)

	// TODO: this is a hack to show the waiting for events indicator on the edge a proper way would be to have a edge state
	// and handle the edge state in the graph builder
	let waitingForEvents = $derived(
		flowRunStatus?.getModuleState(data.targetId)?.type === 'WaitingForEvents' ||
			flowRunStatus?.getModuleState(`${data.sourceId}-v`)?.type === 'WaitingForEvents'
	)

	let flowJob: Job | undefined = $derived(flowRunStatus?.flowJob)
	let runClass = $derived(edgeRunClass(flowRunStatus, data))
	let suspendStatus: Record<string, { job: Job; nb: number }> | undefined = $derived(
		flowRunStatus?.suspendStatus
	)

	let centerY = $derived(
		groupBoundary === 'bottom'
			? targetY
			: groupBoundary === 'top'
				? sourceY + GROUP_TOP_PADDING / 2
				: graph.compactNodes && targetY > sourceY && targetY - sourceY <= NODE.gap.vertical
					? (sourceY + targetY) / 2
					: sourceY + (branchWidth ? 28 : 32)
	)

	let isDragging = $derived(!!moveManager?.dragging)
	let draggedId = $derived(moveManager?.dragging?.moduleId)
	let isValidDropTarget = $derived(
		isDragging &&
			data?.insertable &&
			draggedId !== undefined &&
			!data.disableMoveIds?.includes(draggedId) &&
			source !== draggedId &&
			target !== draggedId
	)
	let isNearestDrop = $derived(
		isValidDropTarget && moveManager?.nearestDropZone?.edgeId === id ? true : false
	)
	let isAdjacentToDragged = $derived(isDragging && (source === draggedId || target === draggedId))

	// Register this edge's drop zone position with the drag manager so proximity
	// detection uses the actual xyflow-computed position rather than re-deriving it.
	$effect(() => {
		if (!data?.insertable || !moveManager) return

		const centerX = sourceX

		moveManager.registerDropZone(id, {
			sourceId: data.sourceId,
			targetId: data.targetId,
			branch: data.branch,
			index: data.index,
			disableMoveIds: data.disableMoveIds ?? [],
			centerX,
			centerY
		})

		return () => moveManager.unregisterDropZone(id)
	})
</script>

<EdgeLabel x={sourceX} y={centerY} class="base-edge" style="">
	{#if waitingForEvents && flowJob && flowJob.type === 'QueuedJob'}
		<!-- The test panel holds the approval's buttons, for the draft's graph and a past run's alike. -->
		{#if testSession}
			{#if flowRunStatus?.getModuleState(`${data.sourceId}-v`)?.type === 'WaitingForEvents'}
				<span
					class="flex items-center gap-1 rounded bg-surface-tertiary px-2 text-xs text-violet-700 dark:text-violet-400"
				>
					<Hourglass size={12} /> Waiting for approval
				</span>
			{/if}
		{:else}
			<div
				class="px-2 py-0.5 rounded-md bg-surface shadow-md text-violet-700 dark:text-violet-400 text-xs flex items-center gap-1"
			>
				<Hourglass size={12} />
				<div class="flex">
					<span class="dot">.</span>
					<span class="dot">.</span>
					<span class="dot">.</span>
				</div>
			</div>
			<div
				class={'fixed top-1/2 -translate-y-1/2 left-[170px] h-fit w-fit rounded-md bg-surface flex items-center justify-center p-2 ml-2 shadow-md'}
			>
				{#if flowJob && flowJob.flow_status?.modules?.[flowJob.flow_status?.step]?.type === 'WaitingForEvents'}
					<FlowStatusWaitingForEvents
						job={flowJob}
						workspaceId={flowJob.workspace_id}
						isOwner={data.isOwner}
						light
					/>
				{:else if suspendStatus && Object.keys(suspendStatus).length > 0}
					<div class="flex gap-2 flex-col">
						{#each Object.values(suspendStatus) as suspendCount (suspendCount.job.id)}
							<FlowStatusWaitingForEvents
								job={suspendCount.job}
								workspaceId={suspendCount.job.workspace_id}
								isOwner={data.isOwner}
								light
							/>
						{/each}
					</div>
				{/if}
			</div>
		{/if}
	{:else if isDragging && isValidDropTarget}
		<div class="edgeButtonContainer nodrag nopan" style:transform="translate(-50%, -50%)">
			<div
				class="relative flex items-center justify-center"
				style="width: {branchWidth ?? NODE.width}px; height: 20px;"
			>
				{#if isNearestDrop}
					<div class="absolute inset-0 rounded-md bg-accent/5 transition-opacity duration-150"
					></div>
				{/if}
				{@render dropTargetIndicator(isNearestDrop)}
			</div>
		</div>
	{:else if data?.insertable && !groupBoundary && !$useDataflow && !moveManager?.movingModuleId && !isDragging}
		<div
			class="edgeButtonContainer group/insert nodrag nopan top-0"
			style:transform="translate(-50%, -50%)"
		>
			<InsertModulePopover
				bind:this={picker}
				triggerLabel={firstStep ? 'Add first step' : `Add step ${insertLocation}`}
				disableAi={data.disableAi}
				allowTrigger={data.index == 0}
				on:new={(e) => {
					data?.eventHandlers.insert({
						sourceId: data.sourceId,
						targetId: data.targetId,
						branch: data.branch,
						index: data.index,
						kind: e.detail.kind,
						inlineScript: e.detail.inlineScript,
						agentPath: e.detail.agentPath
					})
				}}
				on:pickScript={(e) => {
					// console.log('pickScript', e)
					data?.eventHandlers.insert({
						sourceId: data.sourceId,
						targetId: data.targetId,
						branch: data.branch,
						index: data.index,
						script: e.detail,
						kind: e.detail.kind
					})
				}}
				on:pickFlow={(e) => {
					// console.log('pickFlow', e)
					data?.eventHandlers.insert({
						sourceId: data.sourceId,
						targetId: data.targetId,
						branch: data.branch,
						index: data.index,
						flow: e.detail
					})
				}}
				gutter={0}
			>
				{#snippet trigger()}
					{#if firstStep}
						<span class="flex" {@attach registerFirstPicker}>
							<InsertModuleButton title="Add first step" id="flow-editor-add-step-0" showLabel />
						</span>
					{:else}
						<InsertModuleButton
							title="Add step"
							id={`flow-editor-add-step-${data.index ?? 0}`}
							quiet={graph.compactNodes && !graph.showInsertButtons}
						/>
					{/if}
				{/snippet}
			</InsertModulePopover>
		</div>
	{/if}

	{#if moveManager?.movingModuleId && data?.insertable}
		<div class="edgeButtonContainer nodrag nopan" style:transform="translate(-50%, -50%)">
			{#if !(moveManager.movingIds ?? [moveManager.movingModuleId]).some( (id) => data.disableMoveIds?.includes(id) )}
				<button
					data-move-target
					title={`Move ${moveManager.movingIds?.length ? 'selection' : 'step'} ${insertLocation}`}
					onclick={() => {
						data.eventHandlers.insert({
							branch: data.branch,
							sourceId: data.sourceId,
							targetId: data.targetId,
							index: data.index
						})
					}}
					type="button"
					class="group relative flex items-center justify-center"
					style="width: {branchWidth ?? NODE.width}px; height: 20px;"
				>
					<div
						class="absolute inset-0 rounded-md bg-accent/5 opacity-0 group-hover:opacity-100 transition-opacity duration-150"
					></div>
					{@render dropTargetIndicator(false)}
				</button>
			{/if}
		</div>
	{/if}
</EdgeLabel>

{#snippet dropTargetIndicator(highlighted: boolean)}
	<div
		class={twMerge(
			'w-[20px] h-[20px] flex items-center justify-center rounded-md bg-surface-secondary transition-all duration-150 group-hover:text-accent',
			highlighted ? 'text-accent' : 'text-primary'
		)}
	>
		<CircleDot size={12} />
	</div>
{/snippet}

<BaseEdge
	path={completeEdge}
	{markerEnd}
	class={$useDataflow || groupBoundary ? 'hidden' : isAdjacentToDragged ? 'opacity-30' : runClass}
	interactionWidth={0}
	style={undefined}
	label={undefined}
	labelStyle={undefined}
/>

<style>
	.edgeButtonContainer {
		position: absolute;
		font-size: 12pt;
		/* everything inside EdgeLabelRenderer has no pointer events by default */
		/* if you have an interactive element, set pointer-events: all */
		pointer-events: all;
	}

	.dot {
		opacity: 0;
		animation: dotFade 1.5s infinite;
		letter-spacing: 1px;
	}

	.dot:nth-child(2) {
		animation-delay: 0.5s;
	}

	.dot:nth-child(3) {
		animation-delay: 1s;
	}

	@media (prefers-reduced-motion: reduce) {
		.dot {
			animation: none;
			opacity: 1;
		}
	}

	@keyframes dotFade {
		0%,
		100% {
			opacity: 0;
		}
		50% {
			opacity: 1;
		}
	}
</style>
