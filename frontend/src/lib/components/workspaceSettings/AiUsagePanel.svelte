<script lang="ts">
	import { AiService, ApiError, type AITokenUsageBucket, type ModelPriceOverride } from '$lib/gen'
	import { formatUsd, priceSpend, type ModelSpend } from '../copilot/modelPricing'
	import { formatTokenCount } from '../copilot/chat/tokenUsage'
	import SettingCard from '../instanceSettings/SettingCard.svelte'
	import { settingCardProps } from './workspaceSettings'
	import Select from '../select/Select.svelte'
	import ToggleButtonGroup from '../common/toggleButton-v2/ToggleButtonGroup.svelte'
	import ToggleButton from '../common/toggleButton-v2/ToggleButton.svelte'
	import { Button, Drawer, DrawerContent } from '../common'
	import ListRow from '../common/listRow/ListRow.svelte'
	import TextInput from '../text_input/TextInput.svelte'
	import { resource } from 'runed'
	import Tooltip from '../meltComponents/Tooltip.svelte'
	import DataTable from '../table/DataTable.svelte'
	import Head from '../table/Head.svelte'
	import Cell from '../table/Cell.svelte'
	import RowIcon from '../common/table/RowIcon.svelte'
	import { ChevronDown, ChevronRight, MessageSquare, ShieldAlert } from 'lucide-svelte'
	import {
		NO_PATH,
		describeAgent,
		describeInline,
		describeUse,
		describeRunnable,
		describeRunnableUse,
		describeStep,
		useKey,
		type LineInfo,
		type LineKind
	} from './aiUsageLines'

	// Workspace and rates are both passed in rather than read from a store: the
	// settings component that mounts this one also serves the instance scope, and
	// the rates that priced a chat are the workspace's *effective* ones, which an
	// inheriting workspace does not hold itself.
	let {
		workspace,
		modelPricing,
		scope = 'workspace'
	}: {
		workspace: string
		modelPricing: Record<string, ModelPriceOverride>
		scope?: 'workspace' | 'self'
	} = $props()

	type GroupBy = 'day' | 'user' | 'model' | 'agent'
	type Source = 'all' | 'chat' | 'agent' | 'script'

	/** Lines the card lists before "Show all" hands the rest to the drawer. */
	const CARD_LINES = 6

	let days = $state(30)
	let groupBy = $state<GroupBy>('day')
	let source = $state<Source>('all')
	let drawerOpen = $state(false)
	let search = $state('')
	let expanded = $state<Record<string, boolean>>({})

	const rangeOptions = [
		{ label: 'Last 7 days', value: 7 },
		{ label: 'Last 30 days', value: 30 },
		{ label: 'Last 90 days', value: 90 }
	]

	let usage = resource(
		() => ({ workspace, days, groupBy, scope, source }),
		async ({ workspace, days, groupBy, scope, source }) =>
			workspace
				? {
						groupBy,
						...(await AiService.listAiUsage({
							workspace,
							days,
							groupBy,
							scope,
							source: source === 'all' ? undefined : source
						}))
					}
				: undefined
	)
	// The previous result stays on screen while the next loads, so it is read with its own grouping.
	let shownGroupBy = $derived(usage.current?.groupBy ?? groupBy)

	// The API groups by (dimension, provider, model) so every bucket resolves to a
	// single rate; the table folds those back into one line per dimension value.
	type Bucket = ModelSpend & {
		key: string
		agent: string
		chat: boolean
		/** The instance security monitor's triage, filed in `admins` with no step. */
		monitor: boolean
		script: boolean
		requests: number
	}

	function toSpend(bucket: AITokenUsageBucket): Bucket {
		return {
			// Grouping by model has no separate dimension: the model is the key.
			key: shownGroupBy === 'model' ? `${bucket.provider}/${bucket.model}` : bucket.key || '—',
			agent: bucket.agent,
			chat: bucket.source === 'chat',
			monitor: bucket.source === 'security_monitor',
			script: bucket.source === 'script',
			requests: bucket.requests,
			provider: bucket.provider,
			model: bucket.model,
			tokens: {
				input: bucket.input_tokens,
				cacheRead: bucket.cache_read_tokens,
				cacheWrite: bucket.cache_write_tokens,
				output: bucket.output_tokens
			},
			reportedCostUsd:
				bucket.reported_cost_nano_usd != undefined
					? bucket.reported_cost_nano_usd / 1_000_000_000
					: undefined
		}
	}

	let priced = $derived(priceSpend((usage.current?.buckets ?? []).map(toSpend), modelPricing))
	type PricedBucket = (typeof priced.rows)[number]

	type Line = Omit<Partial<LineInfo>, 'kind'> & {
		kind?: LineKind | 'session' | 'monitor'
		key: string
		name: string
		cost: number | undefined
		/** Every model behind this line was billed back by its provider, so the
		 * figure is an invoice rather than an estimate. A line mixing sources — or
		 * one holding a model with no rate, whose spend the figure omits entirely —
		 * makes the weaker claim. */
		reported: boolean
		tokensIn: number
		tokensOut: number
		requests: number
		/** Where a saved agent ran, each its own line. */
		uses: Line[]
	}

	function fold(rows: PricedBucket[], keyOf: (row: PricedBucket) => string): Line[] {
		const byKey = new Map<string, Line>()
		for (const row of rows) {
			const key = keyOf(row)
			const line = byKey.get(key) ?? {
				key,
				name: key,
				cost: undefined,
				reported: true,
				tokensIn: 0,
				tokensOut: 0,
				requests: 0,
				uses: []
			}
			line.tokensIn += row.tokens.input + row.tokens.cacheRead + row.tokens.cacheWrite
			line.tokensOut += row.tokens.output
			line.requests += row.requests
			if (row.cost !== undefined) {
				line.cost = (line.cost ?? 0) + row.cost
			}
			line.reported &&= row.source === 'reported'
			byKey.set(key, line)
		}
		return [...byKey.values()].sort((a, b) => (b.cost ?? 0) - (a.cost ?? 0))
	}

	const INLINE_AGENTS = 'inline:agent'
	const INLINE_SCRIPTS = 'inline:script'

	let lines = $derived.by((): Line[] => {
		if (shownGroupBy !== 'agent') return fold(priced.rows, (row) => row.key)
		const steps = priced.rows.filter((row) => !row.chat && !row.monitor)
		const monitor = fold(
			priced.rows.filter((row) => row.monitor),
			() => 'Security monitor'
		).map((line) => ({
			...line,
			kind: 'monitor' as const,
			title: 'Security monitor',
			subtitle: 'AI triage of security findings'
		}))
		// A saved agent, script or app is one line, whatever ran as it, and so are inline AI steps
		// and inline script steps. A script row's `agent` is already prefixed (`script:<path>` or
		// `app:<path>`).
		const agentLineKey = (row: PricedBucket) => {
			if (row.agent) return row.script ? row.agent : `agent:${row.agent}`
			if (row.key === NO_PATH) return row.key
			return row.script ? INLINE_SCRIPTS : INLINE_AGENTS
		}
		// A session has no step to break its spend down by, so all of them are one line.
		const sessions = fold(
			priced.rows.filter((row) => row.chat),
			() => 'AI sessions'
		).map((line) => ({
			...line,
			kind: 'session' as const,
			title: 'AI sessions',
			subtitle: 'All sessions, not split by agent'
		}))
		const agents = fold(steps, agentLineKey).map((line) => {
			const members = steps.filter((row) => agentLineKey(row) === line.key)
			if (line.key === INLINE_AGENTS || line.key === INLINE_SCRIPTS) {
				const uses = fold(members, (row) => row.key).map((use) => ({
					...use,
					...describeUse(use.key)
				}))
				return { ...line, ...describeInline(line.key === INLINE_AGENTS ? 'agent' : 'script'), uses }
			}
			if (line.key === NO_PATH) return { ...line, ...describeStep(line.key) }
			const agent = line.key.startsWith('agent:') ? line.key.slice('agent:'.length) : undefined
			const uses = fold(members, (row) => useKey(row.key)).map((use) => ({
				...use,
				...(agent ? describeStep(use.key) : describeRunnableUse(line.key, use.key))
			}))
			return { ...line, ...(agent ? describeAgent(agent) : describeRunnable(line.key)), uses }
		})
		return [...sessions, ...monitor, ...agents].sort((a, b) => (b.cost ?? 0) - (a.cost ?? 0))
	})

	// `agent` is the API's name for this grouping, whose lines are sessions, agents, scripts and apps.
	let groupLabel = $derived(shownGroupBy === 'agent' ? 'origin' : shownGroupBy)
	let cardLines = $derived(lines.slice(0, CARD_LINES))
	let needle = $derived(search.trim().toLowerCase())
	const hit = (line: Line) =>
		[line.crumb, line.title, line.subtitle, line.name].some((text) =>
			text?.toLowerCase().includes(needle)
		)
	// A line the search matched only through its uses opens, so the match is visible.
	const isOpen = (line: Line) => expanded[line.key] ?? (needle !== '' && !hit(line))
	let drawerLines = $derived.by(() => {
		if (!needle) return lines
		return lines
			.map((line) => (hit(line) ? line : { ...line, uses: line.uses.filter(hit) }))
			.filter((line) => hit(line) || line.uses.length > 0)
	})

	function formatCost(line: Pick<Line, 'cost' | 'reported'>): string {
		return line.cost === undefined
			? 'no rate'
			: `${line.reported ? '' : '~'}${formatUsd(line.cost)}`
	}

	// Only a 403 on the workspace scope is a permission problem; reading your own
	// usage is open to any member. Attributing every failure to permissions sends an
	// admin looking for access they already hold, and buries the real cause of the
	// far more common transient ones (an expired session, a database hiccup).
	function usageError(error: unknown): string {
		if (scope === 'workspace' && error instanceof ApiError && error.status === 403) {
			return 'Only workspace admins can read workspace usage.'
		}
		return 'Could not load usage. Try again in a moment.'
	}

	// The headline sums both kinds, so it only escapes the ~ when nothing under it
	// was estimated.
	let totalIsEstimated = $derived(
		priced.rows.some((row) => row.cost !== undefined && row.source !== 'reported')
	)

	const agentsNote =
		"Agents counts AI agent and decision steps on these workspace models, including saved agents, their evaluations and conversations with flows and agents, under the user they run as. Steps on an AI resource of their own and AI Sandbox steps are not counted. Scripts counts the calls scripts, flow steps and app runnables make on these models through the SDK's AI settings connection, under the user they run as. A script run locally is not counted."
</script>

{#snippet usageTable(shown: Line[], inDrawer: boolean)}
	<!-- Fixed: expanding a line adds longer names, which would otherwise widen the first column. -->
	<DataTable size="sm" noBorder={false} rounded={true} tableFixed>
		<Head>
			<tr>
				<Cell head first>{groupLabel}</Cell>
				<Cell head numeric class="w-16">In</Cell>
				<Cell head numeric class="w-16">Out</Cell>
				<Cell head numeric class="w-24">Requests</Cell>
				<Cell head numeric last class="w-28">
					<span class="inline-flex flex-row items-center gap-1">
						Cost
						<Tooltip small placement="left">
							{#snippet text()}
								A cost marked ~ is estimated from this workspace's model rates. A cost without one
								was returned by the provider's API for those requests, and is used as is. "no rate"
								means the model has no price set, so its spend stays out of the total.
							{/snippet}
						</Tooltip>
					</span>
				</Cell>
			</tr>
		</Head>
		<tbody>
			{#each shown as line (line.key)}
				{@render lineRow(line, inDrawer, false)}
				{#if inDrawer && isOpen(line)}
					{#each line.uses as use (use.key)}
						{@render lineRow(use, inDrawer, true)}
					{/each}
				{/if}
			{/each}
		</tbody>
	</DataTable>
{/snippet}

{#snippet lineRow(line: Line, inDrawer: boolean, nested: boolean)}
	{@const lineTitle = line.title ?? line.name}
	<tr class="border-b last:border-b-0 {nested ? 'bg-surface-secondary' : ''}">
		<Cell first class="max-w-md">
			<div class="flex flex-row items-center gap-2 min-w-0 {nested ? 'pl-8' : ''}">
				{#if inDrawer && !nested}
					{#if line.uses.length > 0}
						<Button
							variant="subtle"
							unifiedSize="xs"
							iconOnly
							startIcon={{ icon: isOpen(line) ? ChevronDown : ChevronRight }}
							title={isOpen(line) ? 'Hide where it ran' : 'Show where it ran'}
							onclick={() => (expanded[line.key] = !isOpen(line))}
						/>
					{:else}
						<span class="w-5 shrink-0"></span>
					{/if}
				{/if}
				<ListRow class="p-0 grow min-w-0">
					{#snippet icon()}
						{#if line.kind === 'session'}
							<MessageSquare size={14} class="text-secondary" />
						{:else if line.kind === 'monitor'}
							<ShieldAlert size={14} class="text-secondary" />
						{:else if line.kind}
							<RowIcon kind={line.kind} size={14} />
						{/if}
					{/snippet}
					{#snippet title()}
						{#if line.crumb}
							<span class="shrink-0 font-semibold text-emphasis">{line.crumb}</span>
							<span class="text-hint">›</span>
						{/if}
						{#if line.href}
							<a href={line.href} class="truncate font-semibold text-emphasis hover:underline"
								>{lineTitle}</a
							>
						{:else}
							<span class="truncate font-semibold text-emphasis">{lineTitle}</span>
						{/if}
					{/snippet}
					{#snippet subtitle()}{line.subtitle}{/snippet}
				</ListRow>
			</div>
		</Cell>
		<Cell numeric class="tabular-nums text-secondary">{formatTokenCount(line.tokensIn)}</Cell>
		<Cell numeric class="tabular-nums text-secondary">{formatTokenCount(line.tokensOut)}</Cell>
		<Cell numeric class="tabular-nums text-secondary">{line.requests}</Cell>
		<Cell numeric last class="tabular-nums text-primary">{formatCost(line)}</Cell>
	</tr>
{/snippet}

<SettingCard
	{...scope === 'self'
		? {
				label: `Your AI usage in ${workspace}`,
				description: 'Token spend from your own AI sessions, agents and scripts in this workspace.',
				tooltip: `${agentsNote} Costs are estimated from the workspace's model rates unless the provider reported one.`
			}
		: settingCardProps('ai_usage')}
>
	{#snippet headerAction()}
		{#if usage.current && !usage.error && lines.length > 0}
			<div
				class="flex flex-row items-baseline gap-2 shrink-0"
				title={priced.hasUnpriced
					? 'Models with no rate set are not counted, so this figure is lower than the real spend.'
					: undefined}
			>
				<span class="text-lg font-semibold tabular-nums">
					{priced.total === 0 && priced.hasUnpriced
						? '—'
						: `${totalIsEstimated ? '~' : ''}${formatUsd(priced.total)}`}
				</span>
				<span class="text-xs text-tertiary">
					{usage.current?.truncated ? 'across the rows below' : 'total'}{priced.hasUnpriced
						? ' (partial)'
						: ''}
				</span>
			</div>
		{/if}
	{/snippet}
	<div class="flex flex-col gap-3">
		<div class="flex flex-row items-center gap-2 flex-wrap">
			<div class="w-40">
				<Select items={rangeOptions} bind:value={days} />
			</div>
			<ToggleButtonGroup noWFull bind:selected={groupBy}>
				{#snippet children({ item })}
					<ToggleButton value="day" label="By day" {item} />
					{#if scope !== 'self'}
						<ToggleButton value="user" label="By user" {item} />
					{/if}
					<ToggleButton value="model" label="By model" {item} />
					<ToggleButton value="agent" label="By origin" {item} />
				{/snippet}
			</ToggleButtonGroup>
			<ToggleButtonGroup noWFull bind:selected={source}>
				{#snippet children({ item })}
					<ToggleButton value="all" label="All" {item} />
					<ToggleButton value="chat" label="Sessions" {item} />
					<ToggleButton value="agent" label="Agents" {item} />
					<ToggleButton value="script" label="Scripts" {item} />
				{/snippet}
			</ToggleButtonGroup>
		</div>

		{#if usage.loading && !usage.current}
			<p class="text-xs text-tertiary">Loading…</p>
		{:else if usage.error}
			<p class="text-xs text-tertiary">{usageError(usage.error)}</p>
		{:else if lines.length === 0}
			<p class="text-xs text-tertiary">No AI usage recorded in this period.</p>
		{:else}
			{#if usage.current?.truncated}
				<p class="text-xs text-tertiary">
					More rows matched than are shown; the highest-volume ones are listed. Narrow the range or
					group differently to see the rest.
				</p>
			{/if}
			<div class={['transition-opacity', usage.loading && 'opacity-50']}>
				{@render usageTable(cardLines, false)}
			</div>
			{#if lines.length > CARD_LINES || shownGroupBy === 'agent'}
				<div class="flex justify-center">
					<Button
						variant="default"
						unifiedSize="sm"
						onclick={() => {
							search = ''
							expanded = {}
							drawerOpen = true
						}}
					>
						{lines.length > CARD_LINES ? `Show all ${lines.length} lines` : 'Show details'}
					</Button>
				</div>
			{/if}
		{/if}
	</div>
</SettingCard>

<Drawer bind:open={drawerOpen} size="900px">
	<DrawerContent
		title={`AI usage by ${groupLabel}, last ${days} days`}
		on:close={() => (drawerOpen = false)}
	>
		<div class="flex flex-col gap-3">
			<div class="flex flex-row items-center gap-2">
				<div class="grow">
					<TextInput bind:value={search} inputProps={{ placeholder: 'Search the lines' }} />
				</div>
				<span class="text-xs text-tertiary whitespace-nowrap">
					{drawerLines.length} of {lines.length} lines
				</span>
			</div>
			{@render usageTable(drawerLines, true)}
		</div>
	</DrawerContent>
</Drawer>
