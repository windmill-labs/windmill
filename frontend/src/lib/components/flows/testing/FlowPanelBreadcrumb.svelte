<script lang="ts">
	import { getContext } from 'svelte'
	import { ArrowLeft, ChevronDown } from 'lucide-svelte'
	import { Button } from '$lib/components/common'
	import Popover from '$lib/components/meltComponents/Popover.svelte'
	import { FLOW_OVERVIEW_ID } from '$lib/components/graph/selectionUtils.svelte'
	import { parseExpandedSubflowId } from '$lib/components/restartFromStepPath'
	import type { FlowModule } from '$lib/gen'
	import { collectFlowNodes, findFlowNode } from '../flowTree'
	import FlowJobsMenu from '../map/FlowJobsMenu.svelte'
	import type { FlowEditorContext } from '../types'
	import { getFlowTestSession } from './flowTestSession.svelte'

	type Crumb =
		| { kind: 'text'; label: string; select?: string }
		| { kind: 'step'; id: string; summary?: string; select?: string }
		| { kind: 'iteration'; loopId: string }

	const session = getFlowTestSession()
	const { selectionManager, flowStore } = getContext<FlowEditorContext>('FlowEditorContext')
	const selectedId = $derived(selectionManager.getSelectedId())
	const overview = $derived(
		selectedId === FLOW_OVERVIEW_ID || (selectedId === 'Result' && !!session?.visibleRunId)
	)
	let open = $state(false)

	function branchLabel(parent: FlowModule, branch: 'default' | number): string {
		if (branch === 'default') return 'Otherwise'
		const value = parent.value
		const summary =
			value.type === 'branchone' || value.type === 'branchall'
				? value.branches[branch]?.summary
				: undefined
		return summary || `Branch ${branch + 1}`
	}

	// The iteration shows only for a loop that ran in the run on screen.
	function iterationOf(loopId: string): Crumb[] {
		if (!session?.moduleStates[loopId]?.flow_jobs?.length) return []
		const type = findFlowNode(flowStore.val.value, loopId)?.module.value.type
		return type === 'forloopflow' || type === 'whileloopflow' ? [{ kind: 'iteration', loopId }] : []
	}

	function stepCrumbs(id: string): Crumb[] {
		const node = findFlowNode(flowStore.val.value, id)
		if (!node) return toolCrumbs(id)
		const { module, location } = node
		const step: Crumb = { kind: 'step', id, summary: module.summary, select: id }
		switch (location.type) {
			case 'forloop':
			case 'whileloop':
				return [...stepCrumbs(location.parentId), ...iterationOf(location.parentId), step]
			case 'branchone-default':
				return [...branchCrumbs(location.parentId, 'default'), step]
			case 'branchone-branch':
			case 'branchall-branch':
				return [...branchCrumbs(location.parentId, location.branchIndex), step]
			case 'aiagent':
				return [
					...stepCrumbs(location.parentId),
					{ kind: 'text', label: module.summary || id, select: id }
				]
			default:
				return [step]
		}
	}

	function branchCrumbs(parentId: string, branch: 'default' | number): Crumb[] {
		const parent = findFlowNode(flowStore.val.value, parentId)?.module
		if (!parent) return []
		return [
			...stepCrumbs(parentId),
			{
				kind: 'text',
				label: branchLabel(parent, branch),
				select: `${parentId}-branch-${branch}`
			}
		]
	}

	// A tool that is not a step of the flow (an MCP server, a web search) is not in the flow's
	// tree: it is looked up in the tools of each AI agent.
	function toolCrumbs(id: string): Crumb[] {
		for (const { module } of collectFlowNodes(flowStore.val.value)) {
			if (module.value.type !== 'aiagent') continue
			const tool = module.value.tools?.find((tool) => tool.id === id)
			if (tool) {
				return [...stepCrumbs(module.id), { kind: 'text', label: tool.summary || id, select: id }]
			}
		}
		return []
	}

	function subflowCrumbs(steps: string[], leaf: string): Crumb[] {
		const [first, ...deeper] = steps
		return [
			...stepCrumbs(first),
			...deeper.map(
				(id, i): Crumb => ({
					kind: 'step',
					id,
					select: `subflow:${steps.slice(0, i + 2).join(':')}`
				})
			),
			{ kind: 'step', id: leaf }
		]
	}

	const path = $derived.by((): Crumb[] => {
		if (!session || overview || selectionManager.selectedIds.length > 1) return []
		const subflow = parseExpandedSubflowId(selectedId)
		if (subflow) return subflowCrumbs(subflow.subflowSteps, subflow.leaf)
		const branch = selectedId.match(/^(.+)-branch-(default|\d+)$/)
		if (branch)
			return branchCrumbs(branch[1], branch[2] === 'default' ? 'default' : Number(branch[2]))
		return [...stepCrumbs(selectedId), ...iterationOf(selectedId)]
	})
	const current = $derived(path.findLastIndex((item) => item.kind !== 'iteration'))
	const iteration = $derived(path.findLast((item) => item.kind === 'iteration'))
	const parents = $derived(path.slice(0, Math.max(current, 0)).filter((item) => item !== iteration))
</script>

{#snippet iterationPicker(id: string)}
	{@const loop = session?.moduleStates[id]}
	<FlowJobsMenu
		id="panel-{id}"
		moduleId={id}
		flowJobs={loop?.flow_jobs}
		flowJobsSuccess={loop?.flow_jobs_success}
		flowJobsLabels={loop?.flow_jobs_labels}
		selected={loop?.selectedForloopIndex ?? 0}
		selectedManually={false}
		showIcon={false}
		onSelectedIteration={session?.selectIteration}
	/>
{/snippet}

{#if session && !overview}
	{@const label = session.visibleRunId ? 'Back to flow run' : 'Back to flow'}
	<nav aria-label="Flow navigation" class="flex shrink-0 items-center gap-1">
		<Button
			unifiedSize="sm"
			variant="subtle"
			iconOnly
			startIcon={{ icon: ArrowLeft }}
			title={label}
			aria-label={label}
			onClick={() => selectionManager.selectId(FLOW_OVERVIEW_ID, { openPanel: true })}
		/>
		{#if parents.length}
			<Popover
				placement="bottom-start"
				bind:isOpen={open}
				triggerAttrs={{ 'aria-label': 'Show parent steps', title: 'Show parent steps' }}
				class="flex h-7 items-center rounded-md px-1 text-secondary hover:bg-surface-hover data-[state=open]:bg-surface-secondary"
				contentClasses="max-w-60"
			>
				{#snippet trigger()}<ChevronDown size={16} />{/snippet}
				{#snippet content()}
					<div class="flex flex-col items-start gap-1 p-1">
						{#each parents as parent, index (index)}
							{#if parent.kind === 'iteration'}
								{@render iterationPicker(parent.loopId)}
							{:else}
								{@const title = parent.kind === 'step' ? parent.summary || parent.id : parent.label}
								<Button
									unifiedSize="sm"
									variant="subtle"
									{title}
									onClick={() => {
										open = false
										if (parent.select) selectionManager.selectId(parent.select, { openPanel: true })
									}}><span class="max-w-48 truncate">{title}</span></Button
								>
							{/if}
						{/each}
					</div>
				{/snippet}
			</Popover>
		{/if}
		{#if iteration}
			{@render iterationPicker(iteration.loopId)}
		{/if}
	</nav>
{/if}
