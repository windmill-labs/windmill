<script lang="ts">
	import { createEventDispatcher, untrack } from 'svelte'
	import { Alert, Badge, ButtonType, Skeleton } from '$lib/components/common'
	import { capitalize } from '$lib/utils'
	import NoItemFound from '$lib/components/home/NoItemFound.svelte'
	import { appIconMap } from '$lib/components/icons/appIcon.svelte'
	import { listHubIntegrationsShared } from '$lib/components/displayNameLoaders'
	import ListFilters from '$lib/components/home/ListFilters.svelte'
	import { ScriptService, type HubScriptKind } from '$lib/gen'
	import { Loader2 } from 'lucide-svelte'
	import TextInput from '$lib/components/text_input/TextInput.svelte'
	import { disableHubStore } from '$lib/stores'
	import { logHubScriptPick } from '$lib/utils/featureUsage'
	import {
		alphabetical,
		byPopularity,
		localCountsByIntegration
	} from '$lib/components/pickerPopularity'
	import { useOperatingWorkspace } from '$lib/components/operatingWorkspace.svelte'
	import { sentAllowed, useHubPicks } from '$lib/hubPicks'
	import HubTextSearchNotice from './HubTextSearchNotice.svelte'

	const operatingWorkspace = useOperatingWorkspace()
	const hubPicks = useHubPicks()

	interface Props {
		kind?: HubScriptKind & string
		filter?: string
		syncQuery?: boolean
		children?: import('svelte').Snippet
		size?: ButtonType.UnifiedSize
	}

	let {
		kind = 'script',
		filter = $bindable(''),
		syncQuery = false,
		children,
		size = 'md'
	}: Props = $props()

	let loading = $state(false)
	let hubNotAvailable = $state(false)

	const dispatch = createEventDispatcher()

	let appFilter: string | undefined = $state(undefined)
	let items: {
		path: string
		summary: string
		/** The hub's own wording, before `summary` is rewritten as the display label. */
		hubSummary: string
		id: number
		version_id: number
		ask_id: number
		app: string
		kind: HubScriptKind
	}[] = $state([])

	let allApps: string[] = $state([])
	let popularity: (a: string, b: string) => number = $state(alphabetical)
	let apps: string[] = $derived.by(() =>
		filter.length > 0
			? Array.from(new Set(items?.map((x) => x.app) ?? [])).sort(popularity)
			: allApps.filter((app) => $hubPicks.allows(app, true))
	)

	async function getAllApps(filterKind: typeof kind) {
		if ($disableHubStore) return
		try {
			hubNotAvailable = false
			// Independent reads, so they share one round trip before first paint.
			const [integrations, local] = await Promise.all([
				listHubIntegrationsShared(filterKind),
				$operatingWorkspace ? localCountsByIntegration($operatingWorkspace) : {}
			])
			const pickCounts = Object.fromEntries(integrations.map((x) => [x.name, x.picks ?? 0]))
			popularity = byPopularity(pickCounts, local)
			allApps = integrations.map((x) => x.name).sort(popularity)
		} catch (err) {
			console.error('Hub is not available')
			allApps = []
			hubNotAvailable = true
		}
	}

	let startTs = 0
	async function applyFilter(
		filter: string,
		filterKind: typeof kind,
		appFilter: string | undefined
	) {
		if ($disableHubStore) return
		try {
			loading = true
			hubNotAvailable = false
			const ts = Date.now()
			startTs = ts
			await new Promise((r) => setTimeout(r, 100))
			if (ts < startTs) return
			const picks = $hubPicks
			const allowed = await sentAllowed(picks.allowed)
			const scripts =
				filter.length > 0
					? await ScriptService.queryHubScripts({
							text: `${filter}`,
							limit: 20,
							kind: filterKind,
							app: appFilter,
							allowed
						})
					: ((
							await ScriptService.getTopHubScripts({
								limit: 20,
								app: appFilter,
								kind: filterKind,
								allowed
							})
						).asks ?? [])
			if (ts !== startTs) return
			loading = false
			items = scripts
				.filter((x: { app: string; read_only?: boolean }) => picks.allows(x.app, x.read_only))
				.map(
					(x: {
						summary: string
						version_id: number
						id: number
						ask_id: number
						app: string
						kind: HubScriptKind
					}) => ({
						...x,
						path: `hub/${x.version_id}/${x.app}/${x.summary.toLowerCase().replaceAll(/\s+/g, '_')}`,
						// `summary` below becomes the display label; keep the hub's own wording,
						// which is what telemetry keys off.
						hubSummary: x.summary,
						summary: `${x.summary} (${x.app})`
					})
				)
			hubNotAvailable = false
		} catch (err) {
			hubNotAvailable = true
			console.error('Hub not available')
			loading = false
		}
	}

	async function handlePick(item: (typeof items)[number]) {
		if (item.path.startsWith('hub/')) {
			logHubScriptPick(
				{ version_id: item.version_id, app: item.app, summary: item.hubSummary },
				'picker'
			)
			// Not awaited: a hub that cannot be reached would hold the pick until the request times out.
			ScriptService.pickHubScriptByPath({ path: item.path }).catch((error) =>
				console.error('Failed to track hub script pick:', error)
			)
		}

		// Dispatch the event to continue with the selection
		dispatch('pick', item)
	}

	$effect(() => {
		;[filter, kind, appFilter, $hubPicks.allowed]
		untrack(() => applyFilter(filter, kind, appFilter))
	})
	$effect(() => {
		kind
		untrack(() => getAllApps(kind))
	})
</script>

{#if $disableHubStore}
	<!-- Hub disabled, show nothing -->
{:else}
	<div class="w-full flex items-center gap-2">
		{@render children?.()}
		<div class="relative w-full">
			<TextInput
				inputProps={{
					placeholder: 'Search Hub scripts'
				}}
				bind:value={filter}
				class="grow !pr-9"
				{size}
			/>
			{#if loading}
				<Loader2 class="animate-spin text-gray-400 absolute right-2 top-1" />
			{/if}
		</div>
	</div>

	{#if hubNotAvailable}
		<Alert type="warning" title="Hub not available">
			Could not connect to the Windmill Hub. If you are in a closed environment, you can disable the
			Hub in the <a href="/#superadmin-settings?tab=private_hub">instance settings</a>.
		</Alert>
	{:else if (items.length > 0 && apps.length > 0) || !loading}
		<ListFilters {syncQuery} filters={apps} bind:selectedFilter={appFilter} resourceType />
		{#if filter.length > 0}
			<HubTextSearchNotice class="pb-2" />
		{/if}
		{#if items.length == 0 && $hubPicks.allowed && allApps.length > 0}
			<div class="text-xs text-primary font-normal text-center py-4">
				No scripts found in the integrations your role is allowed to use.
			</div>
		{:else if items.length == 0}
			<NoItemFound />
		{:else}
			<ul class="divide-y border rounded-md bg-surface-tertiary">
				{#each items as item (item.path)}
					<li class="flex flex-row w-full">
						<button
							class="p-4 gap-4 flex flex-row grow hover:bg-surface-hover transition-all items-center"
							onclick={() => handlePick(item)}
						>
							<div class="flex items-center gap-4">
								<div class="flex justify-center items-center">
									{#if appIconMap()?.[item['app']]}
										{@const SvelteComponent = appIconMap()![item['app']]}
										<SvelteComponent height={18} width={18} />
									{/if}
								</div>

								<div class="w-full text-left">
									<div class="text-emphasis flex-wrap text-xs font-semibold mb-1">
										{item.summary ?? ''}
									</div>
									<div class="text-secondary text-2xs font-normal">
										{item.path}
									</div>
								</div>
							</div>
							{#if kind !== 'script'}
								<Badge color="gray" baseClass="border">{capitalize(kind)}</Badge>
							{/if}
						</button>
					</li>
				{/each}
			</ul>
		{/if}
		{#if items.length == 20}
			<div class="text-primary text-xs font-normal py-4">
				There are more items than being displayed. Refine your search.
			</div>
		{/if}
	{:else}
		{#each Array(10).fill(0) as _}
			<Skeleton layout={[0.5, [4]]} />
		{/each}
	{/if}
{/if}
