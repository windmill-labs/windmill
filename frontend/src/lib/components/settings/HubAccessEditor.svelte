<script lang="ts">
	import { Alert, Button, Skeleton } from '$lib/components/common'
	import Checkbox from '$lib/components/common/checkbox/Checkbox.svelte'
	import { MultiSelection } from '$lib/components/common/table/multiSelection.svelte'
	import SelectableIcon from '$lib/components/common/table/SelectableIcon.svelte'
	import SelectionBar from '$lib/components/common/table/SelectionBar.svelte'
	import ToggleButton from '$lib/components/common/toggleButton-v2/ToggleButton.svelte'
	import ToggleButtonGroup from '$lib/components/common/toggleButton-v2/ToggleButtonGroup.svelte'
	import DropdownV2 from '$lib/components/DropdownV2.svelte'
	import TextInput from '$lib/components/text_input/TextInput.svelte'
	import IconedResourceType from '$lib/components/IconedResourceType.svelte'
	import { listHubIntegrationsShared } from '$lib/components/displayNameLoaders'
	import { integrationDisplayName } from '$lib/components/resourceTypeDisplay'
	import { disableHubStore, hubBaseUrlStore } from '$lib/stores'
	import type { HubAccess, HubAccessList } from '$lib/gen'
	import { ChevronDown, ExternalLink } from 'lucide-svelte'
	import { twMerge } from 'tailwind-merge'
	import { untrack, type Snippet } from 'svelte'

	type Level = HubAccess | 'none'

	interface Props {
		/** `null` is every integration at Write, those the Hub adds later included. */
		value: HubAccessList | null
		/** The list as saved, which a row that differs from it shows struck through. */
		saved: HubAccessList | null
		onchange: (value: HubAccessList) => void
		/** Buttons at the right end of the search line. */
		actions?: Snippet
	}

	let { value, saved, onchange, actions }: Props = $props()

	/** The Hub's integrations, lowercased as the server reads the list and the Hub's integration
	 *  page its slug: the Hub can hold both `Slack` and `slack`. */
	let hubNames: Set<string> = $state(new Set())
	let loading = $state(!$disableHubStore)
	let hubUnavailable = $state($disableHubStore)
	if (!$disableHubStore) {
		listHubIntegrationsShared()
			.then(
				(i) => (hubNames = new Set(i.map((e) => e.name.toLowerCase()))),
				() => (hubUnavailable = true)
			)
			.finally(() => (loading = false))
	}

	// A listed integration shows even if the Hub is down or no longer has it. The saved ones come
	// first, and a row does not move while its level changes.
	const all = $derived.by(() => {
		const first = new Set(Object.keys(saved ?? {}))
		const listed = Object.keys(value ?? {})
		const names = [...first, ...listed, ...hubNames]
		return Array.from(new Set(names))
			.map((name) => ({ name, label: integrationDisplayName(name) }))
			.sort(
				(a, b) =>
					Number(first.has(b.name)) - Number(first.has(a.name)) || a.label.localeCompare(b.label)
			)
	})

	const levelIn = (list: HubAccessList | null, name: string): Level =>
		list ? (list[name] ?? 'none') : 'write'
	const level = (name: string): Level => levelIn(value, name)
	const savedLevel = (name: string): Level => levelIn(saved, name)
	// Turning "all integrations" into a list needs every integration's name, which only the Hub knows.
	const locked = $derived(value === null && hubUnavailable)
	const LEVEL_LABELS: Record<Level, string> = { none: 'None', read: 'Read', write: 'Write' }
	const LEVEL_TOOLTIPS: Record<Level, string> = {
		none: 'No script',
		read: 'Only the scripts that do not change data',
		write: 'Every approved script'
	}

	const VIEWS: { id: string; label: string; keep: (name: string) => boolean; empty: string }[] = [
		{ id: 'all', label: 'All integrations', keep: () => true, empty: 'No integrations here.' },
		{
			id: 'allowed',
			label: 'Allowed',
			keep: (n) => level(n) !== 'none',
			empty: 'No integration is allowed yet.'
		},
		{
			id: 'none',
			label: 'Not allowed',
			keep: (n) => level(n) === 'none',
			empty: 'Every integration is allowed.'
		},
		{
			id: 'changed',
			label: 'Changed',
			keep: (n) => level(n) !== savedLevel(n),
			empty: 'Nothing changed yet.'
		}
	]
	let viewId = $state('all')
	const view = $derived(VIEWS.find((v) => v.id === viewId) ?? VIEWS[0])
	let search = $state('')
	const query = $derived(search.trim().toLowerCase())
	const found = $derived(
		all.filter(
			({ name, label }) =>
				query === '' || name.includes(query) || label.toLowerCase().includes(query)
		)
	)
	const shown = $derived(found.filter(({ name }) => view.keep(name)))

	let listEl: HTMLElement | undefined = $state()
	const selection = new MultiSelection<{ key: string }>(() => listEl)
	$effect(() => {
		selection.available = !locked
	})
	// Follows `shown` alone: registering reads the selection, which must not re-run this.
	$effect(() => {
		const keys = shown.map((i) => i.name)
		untrack(() => {
			for (const key of keys) selection.register({ key })
			// Only what is on screen stays selected, so a bulk change never reaches a hidden row.
			const visible = new Set(keys)
			const kept = selection.items.filter((i) => visible.has(i.key))
			if (kept.length < selection.items.length) selection.keepOnly(kept.map((i) => i.key))
		})
		return () => untrack(() => keys.forEach((key) => selection.unregister(key)))
	})
	const selected = $derived(selection.items.map((i) => i.key))
	// The level every selected row has, if they all have the same.
	const selectionLevel = $derived.by(() => {
		const levels = new Set(selected.map(level))
		return levels.size === 1 ? [...levels][0] : undefined
	})

	function apply(names: string[], to: Level) {
		const copy: HubAccessList = value
			? { ...value }
			: Object.fromEntries(all.map(({ name }) => [name, 'write' as const]))
		for (const n of names) {
			if (to === 'none') delete copy[n]
			else copy[n] = to
		}
		onchange(copy)
	}

	const changes = $derived.by(() => {
		const names = all.map(({ name }) => name)
		const count = (f: (was: Level, now: Level) => boolean) =>
			names.filter((n) => f(savedLevel(n), level(n))).length
		return [
			[count((was, now) => was === 'none' && now !== 'none'), 'added'],
			[count((was, now) => was !== 'none' && now !== 'none' && was !== now), 'changed'],
			[count((was, now) => was !== 'none' && now === 'none'), 'removed']
		]
			.filter(([n]) => n)
			.map(([n, what]) => `${n} ${what}`)
			.join(', ')
	})

	const summary = $derived.by(() => {
		const levels = value ? Object.values(value) : all.map(({ name }) => level(name))
		const read = levels.filter((l) => l === 'read').length
		return levels.length === 0
			? 'No Hub scripts are allowed'
			: `${levels.length} allowed: ${read} read, ${levels.length - read} write`
	})
	// Unlike "all integrations", a list never takes the integrations the Hub adds later.
	const leavesAll = $derived(
		value !== null && (saved === null || all.every(({ name }) => level(name) !== 'none'))
	)
	const allShownSelected = $derived(shown.length > 0 && selected.length === shown.length)
</script>

{#snippet icon(name: string)}
	<!-- The fallback icon ignores its size. -->
	<div class="shrink-0 [&_svg]:size-4">
		<IconedResourceType {name} silent height="16px" width="16px" />
	</div>
{/snippet}

<div class="flex flex-col gap-2">
	<div class="flex flex-wrap items-center gap-2">
		<TextInput
			bind:value={search}
			size="sm"
			class="w-52 max-w-full"
			inputProps={{ placeholder: 'Search integrations', 'aria-label': 'Search integrations' }}
		/>
		<DropdownV2
			placement="bottom-start"
			fixedHeight={false}
			items={VIEWS.map((v) => ({
				displayName: v.label,
				selected: v.id === view.id,
				action: () => (viewId = v.id)
			}))}
		>
			{#snippet buttonReplacement()}
				<Button
					nonCaptureEvent
					variant="default"
					unifiedSize="sm"
					title="Filter the list"
					endIcon={{ icon: ChevronDown }}
				>
					{view.label}
				</Button>
			{/snippet}
		</DropdownV2>
		{#if actions}
			<div class="ml-auto flex gap-2">{@render actions()}</div>
		{/if}
	</div>

	<!-- svelte-ignore a11y_no_static_element_interactions -->
	<div
		class="flex h-[320px] rounded-md border border-border-light overflow-hidden"
		onkeydown={(e) => {
			if (e.key === 'Escape' && selection.active) {
				// Kept from a surrounding modal, which would close on the same press.
				e.preventDefault()
				e.stopPropagation()
				selection.exit()
			}
		}}
	>
		<div class="relative flex flex-col grow min-w-0 min-h-0 bg-surface-tertiary">
			{#if !locked && !loading}
				<label
					class="flex items-center gap-3 px-3 py-1.5 border-b border-border-light text-xs text-secondary cursor-pointer"
				>
					<Checkbox
						class="w-4 h-4"
						checked={allShownSelected}
						indeterminate={selected.length > 0 && !allShownSelected}
						disabled={shown.length === 0}
						onChange={() => (allShownSelected ? selection.exit() : selection.selectRendered())}
					/>
					Select all {shown.length}
				</label>
			{/if}
			<!-- svelte-ignore a11y_no_noninteractive_tabindex -->
			<div
				bind:this={listEl}
				class={twMerge('grow min-h-0 overflow-y-auto', selection.active ? 'pb-14' : '')}
				tabindex={0}
				aria-label="Integrations"
				onkeydown={(e) => {
					if (!locked && (e.ctrlKey || e.metaKey) && e.key === 'a') {
						e.preventDefault()
						selection.selectRendered()
					}
				}}
			>
				{#if hubUnavailable}
					<div class="p-3">
						<Alert type="warning" size="xs" title="Couldn't reach the Hub">
							The list of integrations can't be loaded. Only the integrations this role names are
							shown. The role keeps its setting.
						</Alert>
					</div>
				{/if}
				{#if loading}
					<div class="p-3"><Skeleton layout={[[2], 0.5, [2], 0.5, [2]]} /></div>
				{:else}
					<div class="flex flex-col divide-y divide-border-light">
						{#each shown as { name, label } (name)}
							{@const page = hubNames.has(name) && `${$hubBaseUrlStore}/integrations/${name}`}
							<!-- svelte-ignore a11y_click_events_have_key_events -->
							<div
								data-row-selection-key={name}
								class={twMerge(
									'group/row flex items-center gap-3 px-3 py-1.5 hover:bg-surface-hover',
									selection.has(name) ? 'bg-surface-accent-selected' : '',
									selection.active ? 'cursor-pointer select-none' : ''
								)}
								onclick={(e) => {
									// As on Home: in selection mode the row toggles, but not through its controls.
									if (!selection.active) return
									if ((e.target as HTMLElement).closest('a, button, input')) return
									selection.toggle(name, e.shiftKey)
								}}
							>
								<SelectableIcon rowSelection={selection.rowSelection(name)}>
									{@render icon(name)}
								</SelectableIcon>
								<div class="grow min-w-0 flex flex-wrap items-center gap-x-2">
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
								{#if level(name) !== savedLevel(name)}
									<span class="shrink-0 text-2xs text-secondary" title="Saved value">
										<span class="line-through">{LEVEL_LABELS[savedLevel(name)]}</span> →
									</span>
								{/if}
								<div class="shrink-0">
									<!-- Bound, not passed: once clicked, the group keeps its own copy of a plain
									     prop and misses a bulk change. The setter also hears bulk changes. -->
									<ToggleButtonGroup
										noWFull
										disabled={locked}
										bind:selected={
											() => level(name), (v) => v !== level(name) && apply([name], v as Level)
										}
									>
										{#snippet children({ item })}
											<ToggleButton value="none" label="None" small {item} />
											<ToggleButton value="read" label="Read" small {item} />
											<ToggleButton value="write" label="Write" small {item} />
										{/snippet}
									</ToggleButtonGroup>
								</div>
							</div>
						{:else}
							<p class="px-3 py-4 text-xs text-secondary">
								{query !== '' ? `No integration matches "${search.trim()}".` : view.empty}
							</p>
						{/each}
					</div>
				{/if}
			</div>

			{#if selection.active}
				<SelectionBar
					class="absolute bottom-3"
					label={selected.length < shown.length
						? `${selected.length} selected`
						: `All ${shown.length} selected`}
					onExit={() => selection.exit()}
				>
					<span class="text-xs text-secondary">Set to</span>
					<!-- The group ignores `undefined`, so a mixed selection is a value no button has. -->
					<ToggleButtonGroup noWFull selected={selectionLevel ?? ''}>
						{#snippet children({ item })}
							{#each ['none', 'read', 'write'] as const as to (to)}
								<ToggleButton
									value={to}
									label={LEVEL_LABELS[to]}
									tooltip={LEVEL_TOOLTIPS[to]}
									small
									{item}
									onActivate={() => apply(selected, to)}
								/>
							{/each}
						{/snippet}
					</ToggleButtonGroup>
				</SelectionBar>
			{/if}
		</div>
	</div>

	<!-- Without the Hub's list the counts would be wrong, "all" counting as nothing. -->
	{#if !hubUnavailable}
		<span class="text-xs text-secondary">
			{summary}{#if changes !== ''}. <span class="font-semibold text-emphasis">{changes}</span
				>{#if leavesAll}. New Hub integrations start at None{/if}{/if}
		</span>
	{/if}
</div>
