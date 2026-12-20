<script lang="ts">
	import Tooltip from '$lib/components/meltComponents/Tooltip.svelte'
	import { Check, ChevronRight, CircleAlert, CircleDot, ExternalLink } from 'lucide-svelte'
	import Badge from '$lib/components/common/badge/Badge.svelte'
	import { formatAutoDuration } from '$lib/components/runs/durationAxis'
	import type { FlowNodeColorClasses, FlowNodeState } from '$lib/components/graph'
	import { twMerge } from 'tailwind-merge'
	import { AGENT_STEP_ID } from '../conversations/agentEditorChat'
	import { getFlowRunStatusContext } from '$lib/components/graph/flowRunStatus.svelte'
	import { getGraphContext } from '$lib/components/graph/graphContext'

	const flowRunStatus = getFlowRunStatusContext()
	const graph = getGraphContext()

	let iconWidth: number = $state(0)
	let idBadgeWidth: number | undefined = $state(undefined)
	interface Props {
		label?: string
		orderHint?: string
		pinned?: boolean
		path?: string
		pathHref?: string
		id?: string
		bold?: boolean
		editId?: boolean
		disableEditId?: boolean
		nodeState?: FlowNodeState
		colorClasses?: FlowNodeColorClasses
		icon?: import('svelte').Snippet
		onclick?: () => void
		/** In the tooltip, under the status: a note on the step's result. */
		note?: string
		/** In the tooltip, under the status: a preview of the step's result. */
		peek?: import('svelte').Snippet
	}

	let {
		label = '',
		orderHint,
		pinned = false,
		path = '',
		pathHref = undefined,
		id = '',
		bold = false,
		editId = $bindable(false),
		disableEditId = false,
		nodeState,
		colorClasses,
		icon,
		onclick,
		note,
		peek
	}: Props = $props()

	let marginLeft = $derived(Math.max(iconWidth ?? 0, idBadgeWidth ?? 0) * 2 + 32)

	const compactNodes = $derived(!!graph?.compactNodes)
	const didNotRun = $derived(compactNodes && !!id && !!flowRunStatus?.didNotRun(id))
	const running = $derived(compactNodes && nodeState === 'InProgress')
	const completed = $derived(compactNodes && (nodeState === 'Success' || nodeState === 'Failure'))
	const duration = $derived(completed ? flowRunStatus?.getModuleState(id)?.duration_ms : undefined)
	const timing = $derived(duration == null ? undefined : formatAutoDuration(duration))
	const quietId = $derived(compactNodes && !graph?.showStepIds)
</script>

<div
	id={id || undefined}
	class={[
		'relative flex justify-between items-center w-full overflow-hidden rounded-sm text-2xs module text-primary',
		compactNodes ? 'group/step h-full gap-2 px-2' : 'gap-1 p-2'
	]}
>
	<div class="relative flex flex-none items-center">
		{#if running}
			<CircleDot size={16} class="shrink-0 text-orange-600 dark:text-orange-400" />
			{#if orderHint}<span class="sr-only">Running</span>{/if}
		{:else if completed && !pinned}
			{#if nodeState === 'Success'}
				<Check size={16} class="shrink-0 text-green-600 dark:text-green-400" />
				<span class="sr-only">Succeeded</span>
			{:else}
				<CircleAlert size={16} class="shrink-0 text-red-600 dark:text-red-400" />
				<span class="sr-only">Failed</span>
			{/if}
		{:else if icon}
			<div class="flex-none" bind:clientWidth={iconWidth}>
				{@render icon?.()}
			</div>
		{/if}
	</div>

	<Tooltip
		class={compactNodes
			? 'min-w-0 flex-1'
			: 'absolute left-1/2 transform -translate-x-1/2 center-center'}
		style={compactNodes ? '' : `max-width: calc(100% - ${marginLeft}px)`}
	>
		<div
			id={id && graph?.compactNodes ? graph.stepLabelId?.(id) : undefined}
			class={[
				'text-xs truncate',
				compactNodes ? 'text-left' : 'text-center',
				didNotRun && !nodeState ? 'text-secondary' : colorClasses?.text,
				bold ? '!font-bold' : 'font-normal'
			]}
		>
			{label}
		</div>
		{#snippet text()}
			{#if !pathHref || path != label}<div>{label}</div>{/if}
			{#if pathHref}
				<a
					href={pathHref}
					target="_blank"
					rel="noreferrer"
					class="inline-flex items-center gap-1 text-accent hover:underline"
					>{path}<ExternalLink size={12} class="shrink-0" /></a
				>
			{:else if path != '' && path != label}
				<div class="text-secondary">{path}</div>
			{/if}
			{#if didNotRun}
				<div class="mt-1 text-hint">This step was not reached.</div>
			{:else if pinned}
				<div class="mt-1 text-hint">This step used a pinned result and did not run.</div>
			{:else if timing}
				<div class="mt-1 text-hint"
					>{nodeState === 'Failure' ? 'Failed' : 'Succeeded'} · {timing}</div
				>
			{/if}
			{#if note}
				<div class="mt-1 text-hint">{note}</div>
			{/if}
			{@render peek?.()}
		{/snippet}
	</Tooltip>

	{#if (pinned || timing || didNotRun || orderHint || running) && compactNodes}
		<span
			class={[
				'shrink-0 tabular-nums text-secondary',
				quietId && 'group-hover/step:invisible group-focus-within/step:invisible'
			]}
		>
			{didNotRun ? 'Not run' : pinned ? 'Pinned' : (orderHint ?? (running ? 'Running' : timing))}
		</span>
	{/if}
	<div
		class={[
			'flex items-center space-x-2',
			quietId
				? 'absolute right-2 opacity-0 pointer-events-none group-hover/step:opacity-100 group-hover/step:pointer-events-auto focus-within:opacity-100'
				: 'relative'
		]}
		bind:clientWidth={idBadgeWidth}
	>
		<!-- A saved agent's run is that one step, already named by the run page. -->
		{#if id && id !== 'preprocessor' && id !== AGENT_STEP_ID && !id.startsWith('failure') && !id.startsWith('subflow:')}
			<Badge
				color="transparent"
				class="border-none"
				wrapperClass={twMerge(
					'max-w-full rounded-md hover:opacity-60 transition-opacity',
					colorClasses?.badge
				)}
				baseClass={twMerge('!px-1')}
				title={id}
				aria-label={disableEditId ? undefined : `Edit step ID ${id}`}
				clickable={!disableEditId}
				onclick={disableEditId
					? undefined
					: (e) => {
							e?.preventDefault()
							e?.stopPropagation()
							editId = !editId
							onclick?.()
						}}
			>
				<span class="max-w-full text-2xs truncate flex items-center">
					<span class="max-w-12 truncate">
						{id}
					</span>
				</span>
			</Badge>
		{:else if id?.startsWith('subflow:')}
			<!-- The step's own id: the subflow steps it sits in would crowd out the summary, so they
			     are in the badge's tooltip. -->
			<Tooltip class="max-w-full">
				<Badge color="blue" wrapperClass="max-w-full" baseClass="!px-1">
					<span class="block max-w-12 text-2xs truncate">{id.split(':').at(-1)}</span></Badge
				>
				{#snippet text()}
					<div class="flex flex-wrap items-center gap-1">
						{#each id.slice('subflow:'.length).split(':') as step, i (i)}
							{#if i > 0}
								<ChevronRight size={12} class="shrink-0 text-hint" />
							{/if}
							<Badge color="blue" baseClass="!px-1">
								<span class="text-2xs">{step}</span>
							</Badge>
						{/each}
					</div>
				{/snippet}
			</Tooltip>
		{/if}
	</div>
</div>
