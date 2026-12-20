<script lang="ts">
	import { getContext, type ComponentProps } from 'svelte'
	import { Loader2 } from 'lucide-svelte'
	import { twMerge } from 'tailwind-merge'
	import { Button, Section } from '../common'
	import DisplayResult from '../DisplayResult.svelte'
	import DisplayResultControlBar from '../DisplayResultControlBar.svelte'
	import type { groupedFailure, ResultRow, RunFailure } from '../flows/testing/iterationRun'

	type Props = Pick<
		ComponentProps<typeof DisplayResult>,
		| 'result'
		| 'result_stream'
		| 'jobId'
		| 'workspaceId'
		| 'runKey'
		| 'filename'
		| 'language'
		| 'isTest'
		| 'copilot_fix'
		| 'disableExpand'
	> & {
		label?: string
		loading?: boolean
		failure?: Partial<NonNullable<ReturnType<typeof groupedFailure>>>
		summaryRows?: ResultRow[]
		onInspectFailure?: (target: RunFailure) => void
		fillsColumn?: boolean
		compact?: boolean
		cardClass?: string
	}

	let {
		label = 'Result',
		loading = false,
		failure,
		summaryRows,
		onInspectFailure,
		fillsColumn = false,
		compact = false,
		cardClass,
		copilot_fix,
		...output
	}: Props = $props()

	const disableTooltips = getContext('disableTooltips') === true
	let viewer = $state<DisplayResult>()
	let external = $state(false)

	const iterations = $derived(failure?.iterations)
	let fullResult = $derived(!iterations?.length && !summaryRows?.length)

	function groupLabel(count: number) {
		if (!failure?.group) return 'Full result'
		const group =
			failure?.group === 'Iteration'
				? count === 1
					? 'iteration'
					: 'iterations'
				: count === 1
					? 'branch'
					: 'branches'
		return `Results from ${count} ${group}`
	}
</script>

{#snippet toggle()}
	<Button unifiedSize="xs" variant="subtle" onClick={() => (fullResult = !fullResult)}>
		{fullResult ? 'Summary' : 'Full result'}
	</Button>
{/snippet}

{#snippet summary(rows: ResultRow[])}
	<ul class="flex flex-col gap-1 text-xs">
		{#each rows as item, i (i)}
			{@const step = item.target}
			<li class="flex min-w-0 items-start gap-2">
				<span class="w-1/3 max-w-28 shrink-0 truncate font-medium text-emphasis" title={item.label}>
					{item.label}
				</span>
				<span
					class="min-w-0 grow {item.failed
						? 'break-words text-red-600 dark:text-red-300'
						: 'truncate text-primary'}">{item.text}</span
				>
				{#if step && onInspectFailure}
					<Button
						unifiedSize="2xs"
						variant="subtle"
						title={step.summary ?? step.id}
						aria-label={`Inspect ${item.label}`}
						onClick={() => onInspectFailure(step)}>Inspect</Button
					>
				{/if}
			</li>
		{/each}
	</ul>
{/snippet}

<div class="relative flex min-w-0 flex-col gap-1 {fillsColumn ? 'min-h-[120px] max-h-[50%]' : ''}">
	<div class="flex flex-wrap items-center gap-2">
		<!-- Compact, it sits inside a panel that already names it: a caption, not a header. -->
		<h2
			class="mr-auto flex min-w-0 items-baseline gap-1 {compact
				? 'text-xs font-normal text-secondary'
				: 'text-sm font-semibold text-emphasis'}"
		>
			<span class="shrink-0">{label}</span>
			{#if failure?.itemLabel}
				<span class="truncate text-xs font-normal text-primary" title={failure.itemLabel}
					>· {failure.itemLabel}</span
				>
			{/if}
		</h2>
		{@render copilot_fix?.()}
		{#if summaryRows?.length}{@render toggle()}{/if}
		{#if external && viewer && (!summaryRows?.length || fullResult)}
			<DisplayResultControlBar
				result={output.result}
				workspaceId={output.workspaceId}
				jobId={output.jobId}
				filename={output.filename}
				{disableTooltips}
				disableExpand={output.disableExpand}
				on:open-drawer={() => viewer?.openDrawer()}
			/>
		{/if}
	</div>
	<div
		class={twMerge(
			'min-h-0 grow overflow-auto rounded-md',
			compact ? 'p-2 max-h-80 bg-surface-secondary' : 'p-4 border bg-surface-tertiary',
			!compact && (fullResult || !iterations?.length) && 'max-h-[400px]',
			fillsColumn && 'max-h-1/2',
			cardClass
		)}
	>
		{#snippet content()}
			<DisplayResult
				bind:this={viewer}
				{...output}
				growVertical
				externalToolbarAvailable
				on:toolbar-location-changed={({ detail }) => (external = detail === 'external')}
			/>
		{/snippet}
		{#if (failure?.message || (failure?.target && onInspectFailure)) && Array.isArray(output.result)}
			{@const target = failure.target}
			<div class="flex flex-col gap-2">
				<div class="flex flex-wrap items-center justify-between gap-2">
					{#if failure.message}
						<p
							class="text-xs font-medium text-red-600 dark:text-red-300 whitespace-pre-wrap [overflow-wrap:anywhere]"
							>{failure.message}</p
						>
					{/if}
					{#if target && onInspectFailure}
						<Button variant="default" unifiedSize="sm" onClick={() => onInspectFailure(target)}>
							View step inputs and logs
						</Button>
					{/if}
				</div>
				{#key output.jobId}
					<Section
						compact
						small
						label={groupLabel(output.result.length)}
						collapsable
						initiallyCollapsed={!!target || !iterations?.length || iterations.length > 10}
						headerClass="text-primary font-normal"
					>
						{#snippet action()}
							{#if iterations?.length}
								{@render toggle()}
							{/if}
						{/snippet}
						{#if iterations?.length && !fullResult}
							{@render summary(iterations)}
						{:else}
							{@render content()}
						{/if}
					</Section>
				{/key}
			</div>
		{:else if summaryRows?.length && !fullResult}
			{@render summary(summaryRows)}
		{:else if output.result !== undefined || output.result_stream !== undefined}
			{@render content()}
		{:else if loading}
			<Loader2 class="animate-spin" />
		{:else}
			<p class="text-xs text-secondary">No result.</p>
		{/if}
	</div>
</div>
