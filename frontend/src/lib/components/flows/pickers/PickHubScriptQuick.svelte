<script module lang="ts">
	const initialLimit = 20
	const listHubScriptsCached = createCache(
		async ({
			filter,
			kind,
			appFilter,
			limit,
			allowed
		}: {
			filter: string
			kind: HubScriptKind
			appFilter: string | undefined
			limit: number
			allowed?: string
			refreshCount?: number
		}) => {
			if (!get(userStore)) return { rows: [], hasMore: false }
			// Both endpoints take a limit but no offset or total. Probe one extra row before
			// filtering, since older Hubs may ignore the role's integration restrictions.
			const query = { limit: limit + 1, kind, app: appFilter, allowed: await sentAllowed(allowed) }
			const rows = filter
				? await ScriptService.queryHubScripts({ ...query, text: filter })
				: ((await ScriptService.getTopHubScripts(query)).asks ?? [])
			return { rows: rows.slice(0, limit), hasMore: rows.length > limit }
		},
		{ invalidateMs: 1000 * 60 }
	)
</script>

<script lang="ts">
	import { createEventDispatcher, getContext, untrack, type Snippet } from 'svelte'
	import { Alert, Button, Skeleton } from '$lib/components/common'
	import { createCache } from '$lib/utils'
	import { appIconComponent } from '$lib/components/icons/appIcon.svelte'
	import { integrationDisplayName } from '$lib/components/resourceTypeDisplay'
	import { ScriptService, type HubScriptKind } from '$lib/gen'
	import type { quickAccess } from './quickAccess'
	import type { HubView } from './model'
	import type { useHubIntegrations } from './hubIntegrations.svelte'
	import StepPickerRow from './StepPickerRow.svelte'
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
		includeTriggers?: boolean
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
		includeTriggers = false,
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
	const triggerApp = $derived(
		includeTriggers && kind === 'script' && !browsing ? appFilter : undefined
	)
	const requestTriggers = $derived(!!triggerApp && catalog.hasTriggers(triggerApp))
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

	function useResults(getKind: () => HubScriptKind, enabled = () => true) {
		let limit = initialLimit
		const results = usePromise(
			() =>
				listHubScriptsCached({
					appFilter,
					limit,
					filter: searchText,
					kind: getKind(),
					allowed: catalog.picks.allowed,
					refreshCount
				}),
			{ loadInit: false, clearValueOnRefresh: false }
		)
		$effect(() => {
			;[getKind(), appFilter, refreshCount, catalog.picks.allowed]
			limit = initialLimit
			results.clear()
			if (enabled() && catalog.picks.hub && !browsing && searchText === settledText) {
				results.refresh()
			}
		})
		const items = $derived(
			(results.value?.rows ?? [])
				.filter(
					(x) =>
						x.kind === getKind() &&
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
		return {
			get hasMore() {
				return results.status !== 'error' && results.value?.hasMore
			},
			loadMore() {
				if (results.status !== 'ok' || !results.value?.hasMore) return
				limit *= 2
				results.refresh()
			},
			get items() {
				return items
			},
			get status() {
				return results.status
			}
		}
	}

	function loadWhenNear(node: HTMLElement, loadMore: () => void) {
		const observer = new IntersectionObserver(
			(entries) => {
				if (entries.some((entry) => entry.isIntersecting)) loadMore()
			},
			{ root: node.closest('[data-step-list]'), rootMargin: '0px 0px 240px' }
		)
		observer.observe(node)
		return { destroy: () => observer.disconnect() }
	}

	const scripts = useResults(() => kind)
	const triggers = useResults(
		() => 'trigger',
		() => requestTriggers
	)
	const items = $derived(scripts.items)
	// Enter should not insert a trigger while the default step is still loading.
	const showTriggers = $derived(
		requestTriggers &&
			(items.length > 0 ||
				(scripts.status === 'ok' && !scripts.hasMore) ||
				scripts.status === 'error') &&
			(triggers.items.length > 0 || triggers.hasMore)
	)
	const status = $derived((browsing ? catalog : scripts).status)
	const resultKind = $derived(
		kind === 'script' ? 'steps' : kind === 'trigger' ? 'triggers' : 'scripts'
	)
	const failed = $derived(
		[
			status === 'error' && (browsing ? 'integrations' : resultKind),
			requestTriggers && triggers.status === 'error' && 'triggers'
		]
			.filter(Boolean)
			.join(' or ')
	)
	const pending = $derived(
		status === 'loading' ||
			status === 'idle' ||
			(catalog.triggersLoading && (browsing || !!triggerApp || (!!query && !items.length))) ||
			(requestTriggers && (triggers.status === 'loading' || triggers.status === 'idle'))
	)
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

{#snippet rows(results: typeof scripts, isTrigger = false)}
	<ul class="gap-1 flex flex-col">
		{#each results.items as item (item.path)}
			{@const app = integrationDisplayName(item.app)}
			<li class="w-full">
				<StepPickerRow
					value={item.path}
					label={item.hubSummary}
					title={`${item.hubSummary} · ${app}${item.kind === 'trigger' ? ' · Runs first' : ''}`}
					kind="hub"
					trigger={isTrigger}
					path={item.path}
					description={item.description ?? undefined}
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
		{#if results.hasMore}
			{#if results.status === 'loading'}
				<li role="status" class="h-9 center-center text-xs text-secondary">Loading more…</li>
			{:else}
				<li use:loadWhenNear={results.loadMore}>
					<Button variant="subtle" unifiedSize="sm" onClick={results.loadMore}>
						Show more {isTrigger ? 'triggers' : resultKind}
					</Button>
				</li>
			{/if}
		{/if}
	</ul>
{/snippet}

{#if browsing || (!app && query && matches.length)}
	{#if !browsing}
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
		{#if catalog.status === 'loading' || catalog.triggersLoading}
			{#each Array(6) as _, i (i)}
				<div class="h-9 shrink-0 rounded-md bg-surface-hover animate-pulse"></div>
			{/each}
		{:else if browsing && catalog.status === 'ok'}
			<div class="text-xs text-secondary p-2">No matching integrations.</div>
		{/if}
	{/each}
	{#if browsing && customUi?.suggestIntegration !== false}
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
{#if showTriggers}
	<div class="h-6 shrink-0 px-3 flex items-center text-xs font-medium text-secondary">Triggers</div>
	{@render rows(triggers, true)}
	{#if items.length || scripts.hasMore}
		<div class="h-6 shrink-0 px-3 flex items-center text-xs font-medium text-secondary">Steps</div>
	{/if}
{:else if !browsing && !app && query}
	<div class="h-6 shrink-0 px-3 flex items-center text-xs font-medium text-secondary">
		Integration {resultKind}
	</div>
{/if}

{#if !browsing}
	{#if items.length || scripts.hasMore}
		{@render rows(scripts)}
	{:else if pending && !showTriggers}
		{#each Array(6) as _, i (i)}
			<Skeleton layout={[0.1, [1.5]]} />
		{/each}
	{:else if !showTriggers && !failed}
		<div class="text-xs text-secondary text-center py-2 px-3" role="status">
			No {resultKind} found{catalog.picks.allowed ? ' in your allowed integrations' : ''}.
		</div>
	{/if}
	{#if (items.length || showTriggers) && !scripts.hasMore && !triggers.hasMore && customUi?.suggestScript !== false}
		<Button
			variant="subtle"
			unifiedSize="md"
			btnClasses="h-9 px-3 justify-start font-normal"
			href={`${$hubBaseUrlStore}?suggest_script=true`}
			target="_blank"
			endIcon={{ icon: ExternalLink }}
			wrapperClasses="self-start"
		>
			Suggest script
		</Button>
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
