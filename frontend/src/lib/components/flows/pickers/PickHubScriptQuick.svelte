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
	import { createEventDispatcher, getContext, untrack } from 'svelte'
	import { Alert, Button } from '$lib/components/common'
	import { createCache } from '$lib/utils'
	import { appIconComponent } from '$lib/components/icons/appIcon.svelte'
	import { integrationDisplayName } from '$lib/components/resourceTypeDisplay'
	import { ScriptService, type HubScriptKind } from '$lib/gen'
	import type { quickAccess } from './quickAccess'
	import type { useHubIntegrations } from './hubIntegrations.svelte'
	import StepPickerRow from './StepPickerRow.svelte'
	import StepPickerSkeleton from './StepPickerSkeleton.svelte'
	import HubScriptSuggestion from './HubScriptSuggestion.svelte'
	import HubApproval from './HubApproval.svelte'
	import HubTextSearchNotice from './HubTextSearchNotice.svelte'
	import { Circle, ExternalLink } from 'lucide-svelte'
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
		appMode?: boolean
		aiLanguages: ('bun' | 'python3')[]
		onGenerate: (language: 'bun' | 'python3', instructions: string) => void
		integrationKinds: HubScriptKind[]
		catalog: ReturnType<typeof useHubIntegrations>
		recent: ReturnType<typeof quickAccess>
		app?: string
		openIntegration: (app: string) => void
		filter: string
		loading: boolean
		selected?: string
		mixed: boolean
		refreshCount: number
	}

	let {
		kind,
		appMode = false,
		aiLanguages,
		onGenerate,
		integrationKinds,
		catalog,
		recent,
		app,
		openIntegration,
		filter,
		loading = $bindable(),
		selected,
		mixed,
		refreshCount
	}: Props = $props()

	const query = $derived(filter.trim().toLowerCase())
	const approvalHome = $derived(kind === 'approval' && !app && !query)
	const browsing = $derived(approvalHome || (!app && !query))
	const suggestIntegration = $derived(browsing && (kind === 'script' || kind === 'trigger'))
	// Windmill's own scripts are not tied to one outside app, so a plain step's Integrations page
	// leaves Windmill out. Approval and error handler pickers list it: there its scripts (resume
	// endpoints, error logging) are the usual choice. So does a private hub that files all its
	// scripts under it, which would otherwise read as empty.
	const appNames = $derived(
		query || kind !== 'script' || !catalog.defaultNames.length
			? catalog.names
			: catalog.defaultNames
	)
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
	const showCatalogStatus = $derived(mixed || (!app && kind !== 'script'))
	// An integration name on its own should return the same steps as its button.
	const exactApp = $derived(
		!browsing && !app && query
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
	const resultKind = $derived(appMode ? 'scripts' : headings[kind].toLowerCase())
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
		aria-label={appMode ? 'Scripts' : headings[group.kind]}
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

{#if browsing || (!app && query && matches.length)}
	{#if approvalHome || !browsing || (showCatalogStatus && visibleApps.length)}
		<h3
			class="h-6 shrink-0 px-3 flex items-center justify-between text-xs font-normal text-secondary"
		>
			{browsing ? 'Integrations' : 'Matching integrations'}
			{#if showCatalogStatus && visibleApps.length}
				<HubApproval compact={appMode} />
			{/if}
		</h3>
	{/if}
	{#each visibleApps as { name, title } (name)}
		<StepPickerRow
			value={`app/${name}`}
			label={title}
			description="Browse prebuilt {resultKind} for {title}."
			page
			selected={selected === `app/${name}`}
			icon={{ icon: appIconComponent(name) ?? Circle, props: { width: 16, height: 16 } }}
			onSelect={() => openIntegration(name)}
		/>
	{:else}
		{#if browsing && pending}
			<StepPickerSkeleton label="Loading integrations" compact={approvalHome} />
		{:else if browsing && catalog.status === 'ok'}
			<div class="text-xs text-secondary p-2">
				No {resultKind} available {catalog.picks.allowed ? 'for your role' : 'on the Hub'}.
			</div>
		{/if}
	{/each}
	{#if suggestIntegration && !pending && customUi?.suggestIntegration !== false}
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
{#if !browsing}
	{#if searchText && results.status === 'ok' && (!mixed || items.length)}
		<HubTextSearchNotice class="h-6 shrink-0 px-3" />
	{/if}
	{#each groups as group, i (group.kind)}
		{@const grouped = groups.length > 1 || group.kind !== kind}
		{#if grouped || (!app && query)}
			<div
				class="h-6 shrink-0 px-3 flex items-center justify-between text-xs font-normal text-secondary [@media(max-height:544px)]:h-4"
			>
				{grouped ? headings[group.kind] : `Integration ${resultKind}`}
				{#if showCatalogStatus && !visibleApps.length && i === 0}
					<HubApproval compact={appMode} />
				{/if}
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
		<StepPickerSkeleton label="Loading {resultKind}" compact={!!app} />
	{:else if !items.length && !failed}
		<div
			class="text-xs text-secondary text-center py-2 px-3 group-aria-busy/mixed:hidden group-has-[[data-step-result]]/mixed:hidden"
			role="status"
		>
			No {resultKind} found{catalog.picks.allowed ? ' in your allowed integrations' : ''}.
		</div>
	{/if}
{/if}
{#if !suggestIntegration && !hasMore && !pending && !failed && (!mixed || items.length)}
	<HubScriptSuggestion
		suggest={customUi?.suggestScript !== false}
		integration={appFilter && integrationDisplayName(appFilter)}
		query={searchText}
		{kind}
		{aiLanguages}
		{onGenerate}
	/>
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
