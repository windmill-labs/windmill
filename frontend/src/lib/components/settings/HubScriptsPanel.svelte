<script module lang="ts">
	import { ScriptService } from '$lib/gen'
	import { createCache } from '$lib/utils'

	// Above the largest integration (about 1,150 scripts); reaching it means the list is partial.
	const LIMIT = 2000
	// Part of the cache key, so a failed load is retried, and only for the integration that failed.
	const failedReads = new Map<string, number>()
	const scriptsCached = createCache(
		({ app }: { app: string; attempt: number }) =>
			ScriptService.getTopHubScripts({ app, kind: 'script', limit: LIMIT }).then(
				(r) => r.asks ?? [],
				(error) => {
					failedReads.set(app, (failedReads.get(app) ?? 0) + 1)
					throw error
				}
			),
		{ invalidateMs: 60_000, maxSize: 30 }
	)
</script>

<script lang="ts">
	import { Alert, Badge, Button, Skeleton } from '$lib/components/common'
	import TextInput from '$lib/components/text_input/TextInput.svelte'
	import IconedResourceType from '$lib/components/IconedResourceType.svelte'
	import { integrationDisplayName } from '$lib/components/resourceTypeDisplay'
	import type { HubAccess } from '$lib/gen'
	import { hubBaseUrlStore } from '$lib/stores'
	import { capitalize, pluralize } from '$lib/utils'
	import { Check, ExternalLink, Minus, PanelRightClose } from 'lucide-svelte'
	import { resource } from 'runed'

	interface Props {
		name: string
		/** The integration's effective level, the default level included. */
		level: HubAccess
		/** Whether the level comes from the default level. */
		followsDefault: boolean
		/** The integration's Hub page, when the Hub lists it. */
		page: string | false
		onclose: () => void
	}

	let { name, level, followsDefault, page, onclose }: Props = $props()

	const label = $derived(integrationDisplayName(name))
	const scripts = resource(
		() => name,
		(app) => scriptsCached({ app, attempt: failedReads.get(app) ?? 0 })
	)
	let search = $state('')

	const CAP = 150
	const all = $derived(scripts.current ?? [])
	const partial = $derived(all.length >= LIMIT)
	// A Hub older than the flag sends no `read_only` at all.
	const flagged = $derived(all.some((s) => s.read_only !== undefined))
	const readOnlyCount = $derived(all.filter((s) => s.read_only).length)
	const query = $derived(search.trim().toLowerCase())
	const found = $derived(
		query === '' ? all : all.filter((s) => s.summary.toLowerCase().includes(query))
	)
	const groups = $derived(
		flagged
			? [
					{
						title: 'Read-only',
						list: found.filter((s) => s.read_only),
						allowed: level !== 'none',
						need: 'Needs Read',
						empty: `None of ${label}'s scripts is marked read-only yet.`
					},
					{
						title: 'Can write',
						list: found.filter((s) => !s.read_only),
						allowed: level === 'write',
						need: 'Needs Write',
						empty: 'None.'
					}
				]
			: [
					{
						title: 'Scripts',
						list: found,
						allowed: level === 'write',
						need: 'Needs Write',
						empty: 'None.'
					}
				]
	)

	const levelLine = $derived.by(() => {
		const what =
			level === 'none'
				? 'no scripts.'
				: level === 'write'
					? 'all scripts.'
					: !flagged
						? 'only the scripts the Hub marks read-only.'
						: readOnlyCount === 0
							? 'no read-only scripts yet, so this role gets nothing.'
							: `the ${pluralize(readOnlyCount, 'read-only script')}.`
		return `${capitalize(level)}${followsDefault ? ' (default)' : ''}: ${what}`
	})
</script>

<div class="flex flex-col h-full min-h-0 bg-surface-tertiary">
	<div class="flex items-center gap-2 px-3 py-1.5 border-b border-border-light">
		<div class="shrink-0">
			<IconedResourceType {name} silent height="16px" width="16px" />
		</div>
		<div class="grow min-w-0 flex">
			{#if page}
				<Button
					variant="subtle"
					unifiedSize="xs"
					href={page}
					target="_blank"
					title="Open its scripts on the Hub"
					endIcon={{ icon: ExternalLink, classes: 'text-hint' }}
					wrapperClasses="min-w-0"
					btnClasses="min-w-0 px-0 hover:bg-transparent hover:underline"
				>
					<span class="text-xs font-semibold text-emphasis truncate">{label}</span>
				</Button>
			{:else}
				<span class="text-xs font-semibold text-emphasis truncate">{label}</span>
			{/if}
		</div>
		<Button
			variant="subtle"
			unifiedSize="sm"
			iconOnly
			startIcon={{ icon: PanelRightClose }}
			title="Hide panel"
			aria-label="Hide panel"
			onclick={onclose}
		/>
	</div>
	<div class="px-3 py-2 border-b border-border-light">
		<TextInput
			bind:value={search}
			size="sm"
			inputProps={{ placeholder: `Search ${label}'s scripts`, 'aria-label': 'Search scripts' }}
		/>
	</div>
	<div class="grow min-h-0 overflow-y-auto">
		{#if scripts.loading}
			<div class="p-3"><Skeleton layout={[[1], 0.5, [1], 0.5, [1]]} /></div>
		{:else if scripts.error}
			<div class="p-3">
				<Alert type="warning" size="xs" title="Couldn't reach the Hub">
					{label}'s scripts can't be loaded. The role keeps its setting.
				</Alert>
			</div>
		{:else}
			{#if partial}
				<p class="px-3 pt-2 text-2xs text-secondary">
					Only the first {LIMIT} scripts are listed.
				</p>
			{/if}
			{#if !flagged && all.length > 0}
				<p class="px-3 pt-2 text-2xs text-secondary">
					This Hub doesn't mark scripts read-only, so they are shown in one list.
				</p>
			{/if}
			{#each groups as group (group.title)}
				<div
					class="sticky top-0 flex items-center justify-between gap-2 px-3 pt-2 pb-1 bg-surface-tertiary text-xs font-semibold text-secondary"
				>
					<span>{group.title} · {group.list.length}</span>
					{#if group.list.length > 0}
						<Badge color={group.allowed ? 'blue' : 'gray'} verySmall>
							{group.allowed ? 'Allowed' : group.need}
						</Badge>
					{/if}
				</div>
				{#each group.list.slice(0, CAP) as script (script.version_id)}
					<div class="flex items-start gap-2 px-3 py-1 text-xs">
						{#if group.allowed}
							<Check size={12} class="shrink-0 mt-0.5 text-accent" />
						{:else}
							<Minus size={12} class="shrink-0 mt-0.5 text-hint" />
						{/if}
						<Button
							variant="subtle"
							unifiedSize="xs"
							href="{$hubBaseUrlStore}/scripts/{name}/{script.ask_id}/"
							target="_blank"
							title="Open on the Hub"
							wrapperClasses="min-w-0 shrink"
							btnClasses="group/script !h-auto min-w-0 px-0 justify-start text-left hover:bg-transparent hover:underline {group.allowed
								? 'text-primary'
								: 'text-hint'}"
						>
							<!-- One inline span, so the icon follows the last word of a wrapped summary. -->
							<span
								>{script.summary}<ExternalLink
									size={11}
									class="inline ml-1 align-baseline text-hint invisible group-hover/script:visible"
								/></span
							>
						</Button>
					</div>
				{:else}
					<p class="px-3 pb-2 text-xs text-hint">{query !== '' ? 'None match.' : group.empty}</p>
				{/each}
				{#if group.list.length > CAP}
					<p class="pl-8 pr-3 pt-1 pb-2 text-xs text-hint">
						{group.list.length - CAP} more. Search to find one.
					</p>
				{/if}
			{/each}
		{/if}
	</div>
	{#if !scripts.loading && !scripts.error}
		<span class="px-3 py-1.5 border-t border-border-light text-xs text-secondary">{levelLine}</span>
	{/if}
</div>
