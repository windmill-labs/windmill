<script lang="ts">
	import { goto } from '$app/navigation'
	import { workspaceStore } from '$lib/stores'
	import { CircleCheck, CircleSlash, CircleX, EyeOff, Hourglass, Wrench } from 'lucide-svelte'
	import { Button } from '$lib/components/common'
	import RunningStatusIcon from '$lib/components/runs/RunningStatusIcon.svelte'
	import PreviewLink from '../PreviewLink.svelte'
	import FlowSketchCard from '../graph/FlowSketchCard.svelte'
	import { previewRun } from '../graph/sketchSource'
	import DropdownV2 from '$lib/components/DropdownV2.svelte'
	import { useRoleCapabilities } from '$lib/operatorWriteRights'
	import {
		askAI,
		canAskAI,
		itemHref,
		itemTitle,
		runHref,
		shortAge,
		type RecentRun,
		type RecentRunItem
	} from './recentRuns.svelte'

	interface Props {
		item: RecentRunItem
		now: number
		/** Shown before the title when another row carries the same title. */
		prefix?: string
		strip?: boolean
		/** What a click on the row does; without it the row opens the item's page. The run links
		 * open runs either way. */
		onSelect?: (item: RecentRunItem) => void
		/** Resolves the item's failed runs; without it the row offers no resolve action. */
		onResolve?: (item: RecentRunItem) => Promise<void>
		/** Hides the item from the recent runs; without it the row has no menu. */
		onHide?: (item: RecentRunItem) => void
	}

	let { item, now, prefix, strip = true, onSelect, onResolve, onHide }: Props = $props()

	const roleCaps = useRoleCapabilities()
	let resolving = $state(false)
	let menuOpen = $state(false)

	const STRIP_SLOTS = 10
	// The strip reads oldest to newest; the item's runs arrive newest first.
	let slots = $derived.by(() => {
		const runs = item.runs.slice(0, STRIP_SLOTS).reverse()
		return [...Array(STRIP_SLOTS - runs.length).fill(undefined), ...runs] as (
			| RecentRun
			| undefined
		)[]
	})
	let latest = $derived(item.runs[0])
	let failing = $derived(item.status === 'failure')
	let title = $derived(itemTitle(item))
	const latestFlowId = $derived(item.kind === 'flow' ? latest?.id : undefined)
	const latestSketch = $derived(latestFlowId ? previewRun($workspaceStore ?? '', latestFlowId) : undefined)

	const statusLabel = {
		success: 'Succeeded',
		failure: 'Failed',
		resolved: 'Failed, resolved',
		canceled: 'Canceled',
		running: 'Running',
		suspended: 'Awaiting approval'
	}
	// Waiting for a person is neither progress nor trouble: violet, as a suspended job is
	// everywhere else, not running's yellow.
	const barClass = {
		success: 'bg-green-500 dark:bg-green-600',
		failure: 'bg-red-500 dark:bg-red-600',
		resolved: 'bg-orange-300 dark:bg-orange-700',
		canceled: 'bg-gray-400 dark:bg-gray-500',
		running: 'bg-yellow-500',
		suspended: 'bg-violet-400 dark:bg-violet-500'
	}

	function runTooltip(run: RecentRun, summary = false) {
		const at = new Date(run.ran_at).toLocaleTimeString([], {
			hour: '2-digit',
			minute: '2-digit',
			hourCycle: 'h23'
		})
		const parts = summary ? [at] : [statusLabel[run.status], at]
		if (run.duration_ms != undefined) parts.push(formatDuration(run.duration_ms))
		if (!summary) parts.push('open run')
		return parts.join(' · ')
	}

	function formatDuration(ms: number) {
		if (ms < 1000) return `${ms}ms`
		const s = ms / 1000
		if (s < 60) return `${s.toFixed(s < 10 ? 1 : 0)}s`
		return `${Math.floor(s / 60)}m ${Math.round(s % 60)}s`
	}

	function open() {
		if (onSelect) onSelect(item)
		else goto(itemHref(item))
	}
</script>

{#snippet runLink(run: RecentRun, place: 'title' | 'bar' | 'newTab' = 'bar')}
	{@const newest = place === 'newTab'}
	{@const label = place === 'bar' ? runTooltip(run) : `Open the latest run of ${title}${newest ? ' in a new tab' : ''}`}
	{@const className = place === 'title' ? 'min-w-0 truncate hover:underline' : newest
		? 'absolute inset-0 text-right font-medium text-accent opacity-0 group-hover:opacity-100 group-focus-within:opacity-100 hover:underline'
		: `block w-1 h-3 rounded-[1px] ${barClass[run.status]} hover:opacity-70`}
	{@const link = {
		href: runHref(run.id, $workspaceStore),
		'aria-label': label,
		target: newest ? '_blank' : undefined,
		rel: newest ? 'noopener' : undefined
	}}
	{#if item.kind === 'flow'}
		{@const load = run.id === latestFlowId && latestSketch ? latestSketch : previewRun($workspaceStore ?? '', run.id)}
		<PreviewLink {...link} class={className} onClick={(e) => e.stopPropagation()}>
			{#if newest}Open ↗{:else if place === 'title'}{title}{/if}
			{#snippet preview()}
				<FlowSketchCard {load} {title} caption={`Flow run · ${runTooltip(run, true)}`} />
			{/snippet}
		</PreviewLink>
	{:else}
		<a {...link} class={className}
			title={place === 'bar' ? label : undefined}
			onclick={(e) => e.stopPropagation()}>
			{#if newest}Open ↗{:else if place === 'title'}{title}{/if}
		</a>
	{/if}
{/snippet}

<div
	role={onSelect ? 'button' : 'link'}
	tabindex="0"
	aria-label={onSelect ? `Show ${title} in the workspace list` : `Open ${title}`}
	class="group relative flex items-center gap-2.5 min-h-[42px] px-2.5 py-[5px] rounded-md cursor-pointer hover:bg-surface-hover focus-visible:bg-surface-hover outline-none"
	onclick={open}
	onkeydown={(e) => {
		if (e.key === 'Enter' && e.target === e.currentTarget) open()
	}}
>
	<span class="flex w-3.5 shrink-0 justify-center">
		{#if item.status === 'running'}
			<span class="flex text-yellow-500" title="Running"><RunningStatusIcon /></span>
		{:else if item.status === 'suspended'}
			<span class="text-violet-500" title="Awaiting approval"><Hourglass size={14} /></span>
		{:else if failing}
			<CircleX size={14} class="text-red-500" />
		{:else if item.status === 'resolved'}
			<span class="text-orange-500" title="Failed, marked as resolved"><Wrench size={14} /></span>
		{:else if item.status === 'canceled'}
			<CircleSlash size={14} class="text-hint" />
		{:else}
			<CircleCheck size={14} class="text-green-500" />
		{/if}
	</span>

	<span class="flex flex-col min-w-0 flex-1">
		<span
			class="flex min-w-0 text-[12.5px] {failing
				? 'font-semibold text-emphasis'
				: 'font-medium text-primary'}"
		>
			<!-- Capped so a long folder name cannot push the title it disambiguates out of view. -->
			{#if prefix}
				<span class="shrink-0 max-w-[45%] truncate text-hint font-normal">{prefix}</span>
				<span class="shrink-0 whitespace-pre text-hint font-normal">{' / '}</span>
			{/if}
			{#if latest}
				{@render runLink(latest, 'title')}
			{:else}
				<span class="min-w-0 truncate">{title}</span>
			{/if}
		</span>
		<!-- A fixed height: the hover actions are taller than the text, and must not move the row. -->
		<span class="flex items-center gap-1.5 h-4 min-w-0 overflow-x-clip text-[10.5px] text-hint">
			<!-- Gives way first: the hover actions shrink only once the path is gone. -->
			<span class="truncate shrink-[1000] hover:underline" title={onSelect ? 'Show in workspace' : 'Open item'}>{item.path}</span>
			<!-- The header counts failed runs, not failing items: this per-item count shows where its
			     number comes from. -->
			{#if item.failed_runs > 0}
				<span class="shrink-0 text-red-600 dark:text-red-400">{item.failed_runs} failed</span>
				{#if onResolve && $roleCaps.code}
					<span class="hidden group-hover:inline-flex group-focus-within:inline-flex shrink-0">
						<Button
							variant="subtle"
							unifiedSize="2xs"
							btnClasses="!text-accent !text-[10.5px] !px-1 font-medium"
							title="Mark the {item.failed_runs} failed runs of {title} as handled"
							loading={resolving}
							onClick={async (e) => {
								e?.stopPropagation()
								resolving = true
								try {
									await onResolve(item)
								} finally {
									resolving = false
								}
							}}
						>
							{item.failed_runs === 1 ? 'Resolve' : 'Resolve all'}
						</Button>
					</span>
				{/if}
			{/if}
			{#if failing && canAskAI() && latest}
				<button
					class="hidden group-hover:inline group-focus-within:inline min-w-0 truncate font-medium text-ai hover:underline"
					onclick={(e) => {
						e.stopPropagation()
						askAI({ kind: 'run', path: item.path, jobId: latest.id }, 'Why did this run fail?')
					}}
				>
					Ask AI why it failed
				</button>
			{/if}
		</span>
	</span>

	{#if canAskAI() && latest}
		<!-- While Home's composer is open, on the hovered or focused row: the latest run as context,
		     like the cards' `+@`. -->
		<span
			class="hidden shrink-0 group-has-[[data-composer-open]]/home:group-hover:inline-flex group-has-[[data-composer-open]]/home:group-focus-within:inline-flex"
		>
			<Button
				variant="subtle"
				unifiedSize="sm"
				btnClasses="!text-ai font-medium"
				title="Add the latest run to AI session context"
				aria-label="Add the latest run of {title} to AI session context"
				onClick={(e) => {
					e?.stopPropagation()
					askAI({ kind: 'run', path: item.path, jobId: latest.id })
				}}
			>
				+@
			</Button>
		</span>
	{/if}

	{#if strip}
		<span class="flex items-center gap-0.5 shrink-0">
			{#each slots as run, i (run?.id ?? `empty-${i}`)}
				{#if run}
					{@render runLink(run)}
				{:else}
					<span class="block w-1 h-3 rounded-[1px] bg-surface-sunken"></span>
				{/if}
			{/each}
		</span>
	{/if}

	<span class="relative w-[46px] shrink-0 text-right text-[11px] text-hint">
		<span class="group-hover:invisible group-focus-within:invisible">
			{latest ? shortAge(latest, now) : ''}
		</span>
		{#if latest}
			{@render runLink(latest, 'newTab')}
		{/if}
	</span>

	{#if onHide}
		<!-- Kept in the layout while hidden, so revealing it on hover does not move the row. -->
		<span
			class="-mr-1.5 shrink-0 {menuOpen
				? ''
				: 'invisible group-hover:visible group-focus-within:visible'}"
		>
			<DropdownV2
				bind:open={menuOpen}
				size="xs"
				fixedHeight={false}
				items={[
					{
						displayName: 'Hide item from Recently run',
						icon: EyeOff,
						action: () => onHide(item)
					}
				]}
			/>
		</span>
	{/if}
</div>
