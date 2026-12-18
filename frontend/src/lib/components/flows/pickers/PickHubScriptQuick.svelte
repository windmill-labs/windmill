<script module lang="ts">
	const headings: Record<HubScriptKind, string> = {
		script: 'Steps',
		trigger: 'Triggers',
		approval: 'Approvals',
		failure: 'Error handlers'
	}
	const fallbackDescriptions: Partial<Record<HubScriptKind, string>> = {
		trigger: 'Starts the flow when it finds a new event.',
		approval: 'Pauses the flow until someone responds or the request times out.',
		failure: 'Runs if a step causes the flow to fail.'
	}
	const listHubScriptsCached = createCache(
		async ({
			filter,
			kind,
			appFilter,
			limit,
			allowed
		}: {
			filter: string
			kind?: HubScriptKind
			appFilter: string | undefined
			limit: number
			allowed?: string
			refreshCount?: number
		}) => {
			if (!get(userStore)) return { rows: [], hasMore: false }
			const query = { kind, app: appFilter, allowed: await sentAllowed(allowed) }
			// The Hub ranks across kinds and has no offset. Finish a mixed integration before
			// grouping so a low-ranked approval can't appear above a user who has scrolled past it.
			for (;;) {
				const params = { ...query, limit: limit + 1 }
				const rows = filter
					? await ScriptService.queryHubScripts({ ...params, text: filter })
					: ((await ScriptService.getTopHubScripts(params)).asks ?? [])
				if (rows.length <= limit) return { rows, hasMore: false }
				if (kind || !appFilter) return { rows: rows.slice(0, limit), hasMore: true }
				limit *= 2
			}
		},
		{ invalidateMs: 1000 * 60 }
	)
</script>

<script lang="ts">
	import { createEventDispatcher, getContext, untrack, type Snippet } from 'svelte'
	import { Alert, Button } from '$lib/components/common'
	import { createCache } from '$lib/utils'
	import { appIconComponent } from '$lib/components/icons/appIcon.svelte'
	import { integrationDisplayName } from '$lib/components/resourceTypeDisplay'
	import { ScriptService, type HubScriptKind } from '$lib/gen'
	import type { quickAccess } from './quickAccess'
	import type { HubView } from './model'
	import type { useHubIntegrations } from './hubIntegrations.svelte'
	import StepPickerRow from './StepPickerRow.svelte'
	import StepPickerSkeleton from './StepPickerSkeleton.svelte'
	import HubScriptSuggestion from './HubScriptSuggestion.svelte'
	import { Circle, ExternalLink, Puzzle } from 'lucide-svelte'
	import { usePromise } from '$lib/svelte5Utils.svelte'
	import { hubBaseUrlStore, superadmin, userStore } from '$lib/stores'
	import { superadminSettingsHref } from '$lib/components/sidebar/settings'
	import { get } from 'svelte/store'
	import type { FlowBuilderWhitelabelCustomUi } from '$lib/components/custom_ui'
	import { logHubScriptPick } from '$lib/utils/featureUsage'
	import { sentAllowed } from '$lib/hubPicks'
	import { rememberHubStep } from '../hubStepDescription'

	let customUi: undefined | FlowBuilderWhitelabelCustomUi = getContext('customUi')

	const dispatch = createEventDispatcher()

	interface Props {
		kind: HubScriptKind
		aiLanguages: ('bun' | 'python3')[]
		onGenerate: (language: 'bun' | 'python3', instructions: string) => void
		integrationKinds: HubScriptKind[]
		integrationIcons: Snippet
		catalog: ReturnType<typeof useHubIntegrations>
		recent: ReturnType<typeof quickAccess>
		hubView: HubView
		openHub: (view: HubView) => void
		filter: string
		loading: boolean
		selected?: string
		mixed: boolean
		refreshCount: number
	}

	let {
		kind,
		aiLanguages,
		onGenerate,
		integrationKinds,
		integrationIcons,
		catalog,
		recent,
		hubView,
		openHub,
		filter,
		loading = $bindable(),
		selected,
		mixed,
		refreshCount
	}: Props = $props()

	const app = $derived(typeof hubView === 'object' ? hubView.app : undefined)
	const query = $derived(filter.trim().toLowerCase())
	const approvalHome = $derived(kind === 'approval' && hubView === 'home')
	const browseByIntegration = $derived(kind === 'script' || kind === 'trigger')
	const browsing = $derived(hubView === 'integrations' || (browseByIntegration && !app && !query))
	const appNames = $derived(query ? catalog.names : catalog.defaultNames)
	const apps = $derived(
		appNames.map((name) => {
			const title = integrationDisplayName(name)
			return { name, title, slug: name.toLowerCase(), label: title.toLowerCase() }
		})
	)
	const matches = $derived(
		query ? apps.filter(({ slug, label }) => slug.includes(query) || label.includes(query)) : apps
	)
	const visibleApps = $derived(mixed ? matches.slice(0, 6) : matches)
	// An integration name on its own should return the same steps as its button.
	const exactApp = $derived(
		!app && query
			? matches.find(({ slug, label }) => slug === query || label === query)?.name
			: undefined
	)
	const appFilter = $derived(app ?? exactApp)
	const kinds = $derived(appFilter ? integrationKinds : [kind])
	const kindFilter = $derived(kinds.length === 1 ? kinds[0] : undefined)
	const searchText = $derived(exactApp ? '' : filter.trim())
	let settledText = $state('')
	let previousRefresh = untrack(() => refreshCount)
	$effect(() => {
		const text = searchText
		const refresh = refreshCount !== previousRefresh
		previousRefresh = refreshCount
		if (!text || refresh || browsing) {
			settledText = text
			return
		}
		const timer = setTimeout(() => (settledText = text), 120)
		return () => clearTimeout(timer)
	})

	let limit: number
	const results = usePromise(
		() =>
			listHubScriptsCached({
				appFilter,
				limit,
				filter: searchText,
				kind: kindFilter,
				allowed: catalog.picks.allowed,
				refreshCount
			}),
		{ loadInit: false, clearValueOnRefresh: false }
	)
	$effect(() => {
		;[appFilter, refreshCount, catalog.picks.allowed]
		limit = kindFilter ? 20 : 100
		results.clear()
		if (catalog.picks.hub && !browsing && searchText === settledText) results.refresh()
	})
	const items = $derived(
		(results.value?.rows ?? [])
			.filter(
				(x) =>
					kinds.includes(x.kind) &&
					(!appFilter || x.app === appFilter) &&
					catalog.picks.allows(x.app, x.read_only)
			)
			.map((x) => ({
				...x,
				path: `hub/${x.version_id}/${x.app}/${x.summary.toLowerCase().replaceAll(/\s+/g, '_')}`,
				hubSummary: x.summary,
				summary: `${x.summary} (${x.app})`
			}))
	)
	const groups = $derived(
		(query ? [...new Set(items.map((item) => item.kind))] : kinds)
			.map((kind) => ({ kind, rows: items.filter((item) => item.kind === kind) }))
			.filter((group) => group.rows.length)
	)
	const hasMore = $derived(results.status !== 'error' && results.value?.hasMore)
	function loadMore() {
		if (results.status !== 'ok' || !hasMore) return
		limit *= 2
		results.refresh()
	}

	function loadWhenNear(node: HTMLElement) {
		const observer = new IntersectionObserver(
			(entries) => {
				if (entries.some((entry) => entry.isIntersecting)) loadMore()
			},
			{ root: node.closest('[data-step-list]'), rootMargin: '0px 0px 240px' }
		)
		observer.observe(node)
		return { destroy: () => observer.disconnect() }
	}

	const status = $derived((browsing ? catalog : results).status)
	const resultKind = $derived(headings[kind].toLowerCase())
	const failed = $derived(status === 'error' && (browsing ? 'integrations' : resultKind))
	const pending = $derived(status === 'loading' || status === 'idle')
	$effect(() => {
		loading = pending
	})

	function handlePickScript(item: (typeof items)[number]) {
		rememberHubStep(item)
		if (item.kind === 'script') recent.rememberIntegration(item.app)
		logHubScriptPick(
			{ version_id: item.version_id, app: item.app, summary: item.hubSummary },
			'picker'
		)
		// Not awaited: a hub that cannot be reached would hold the pick until the request times out.
		ScriptService.pickHubScriptByPath({ path: item.path }).catch((error) =>
			console.error('Failed to track hub script pick:', error)
		)

		dispatch('pickScript', item)
	}
</script>

{#snippet rows(group: (typeof groups)[number])}
	<ul
		class="gap-1 flex flex-col [@media(max-height:544px)]:gap-0"
		aria-label={headings[group.kind]}
	>
		{#each group.rows as item (item.path)}
			{@const app = integrationDisplayName(item.app)}
			<li class="w-full">
				<StepPickerRow
					value={item.path}
					label={item.hubSummary}
					title={`${item.hubSummary} · ${app}${item.kind === 'trigger' ? ' · Runs first' : ''}`}
					kind="hub"
					secondary={item.kind !== kind && !searchText}
					path={item.path}
					description={item.description?.trim() || fallbackDescriptions[item.kind]}
					hint={appFilter ? undefined : app}
					selected={selected === item.path}
					icon={{
						icon: appIconComponent(item.app) ?? Circle,
						props: { width: 16, height: 16 }
					}}
					onSelect={() => handlePickScript(item)}
				/>
			</li>
		{/each}
	</ul>
{/snippet}

{#if approvalHome}
	<h3 class="h-6 shrink-0 px-3 flex items-center text-xs font-normal text-hint">Integrations</h3>
{/if}
{#if browsing || (!app && query && matches.length)}
	{#if !browsing && !approvalHome}
		<div class="h-6 shrink-0 px-3 flex items-center text-xs font-medium text-secondary">
			Matching integrations
		</div>
	{/if}
	{#each visibleApps as { name, title } (name)}
		<StepPickerRow
			value={`app/${name}`}
			label={title}
			description="Browse prebuilt {resultKind} for {title}."
			page
			selected={selected === `app/${name}`}
			icon={{ icon: appIconComponent(name) ?? Circle, props: { width: 16, height: 16 } }}
			onSelect={() => openHub({ app: name })}
		/>
	{:else}
		{#if browsing && pending}
			<StepPickerSkeleton label="Loading integrations" />
		{:else if browsing && catalog.status === 'ok'}
			<div class="text-xs text-secondary p-2">No matching integrations.</div>
		{/if}
	{/each}
	{#if browsing && !pending && customUi?.suggestIntegration !== false}
		<Button
			variant="subtle"
			unifiedSize="md"
			btnClasses="h-9 px-3 justify-start font-normal"
			wrapperClasses="self-start"
			href={`${$hubBaseUrlStore}?suggest_integration=true`}
			target="_blank"
			endIcon={{ icon: ExternalLink }}
		>
			Suggest integration
		</Button>
	{/if}
{/if}
{#if !browseByIntegration && hubView === 'home' && !query}
	<StepPickerRow
		value="integrations"
		label="Browse by integration"
		description="Choose an integration to browse its prebuilt {resultKind}."
		hint={integrationIcons}
		page
		selected={selected === 'integrations'}
		icon={{ icon: Puzzle }}
		onSelect={() => openHub('integrations')}
	/>
{/if}
{#if !browsing}
	{#each groups as group (group.kind)}
		{@const grouped = groups.length > 1 || group.kind !== kind}
		{#if grouped || (!app && query && !approvalHome)}
			<div
				class="h-6 shrink-0 px-3 flex items-center text-xs font-normal text-hint [@media(max-height:544px)]:h-4"
			>
				{grouped ? headings[group.kind] : `Integration ${resultKind}`}
			</div>
		{/if}
		{@render rows(group)}
	{/each}
	{#if hasMore}
		{#if results.status === 'loading'}
			<div role="status" class="h-9 center-center text-xs text-secondary">Loading more…</div>
		{:else}
			<div use:loadWhenNear>
				<Button variant="subtle" unifiedSize="sm" onClick={loadMore}>
					Show more {resultKind}
				</Button>
			</div>
		{/if}
	{:else if !items.length && pending}
		<StepPickerSkeleton label="Loading {resultKind}" compact={!!app || approvalHome} />
	{:else if !items.length && !failed}
		<div class="text-xs text-secondary text-center py-2 px-3" role="status">
			{#if approvalHome}
				No matching integration approvals.
			{:else}
				No {resultKind} found{catalog.picks.allowed ? ' in your allowed integrations' : ''}.
			{/if}
		</div>
	{/if}
	{#if !hasMore && !pending && !failed && (!mixed || items.length)}
		<HubScriptSuggestion
			suggest={customUi?.suggestScript !== false}
			integration={appFilter && integrationDisplayName(appFilter)}
			query={searchText}
			{kind}
			{aiLanguages}
			{onGenerate}
		/>
	{/if}
{/if}
{#if catalog.picks.hub && failed}
	<Alert
		type="warning"
		title="Couldn’t load {failed}"
		size="xs"
		descriptionClass="flex flex-wrap items-center gap-1"
	>
		Refresh to try again.
		{#if $superadmin}
			<Button
				variant="subtle"
				unifiedSize="xs"
				tone="warning"
				href="/{superadminSettingsHref('private_hub')}"
				target="_blank"
				endIcon={{ icon: ExternalLink }}
			>
				Instance settings
			</Button>
		{/if}
	</Alert>
{/if}
