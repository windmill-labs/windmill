<script lang="ts">
	import { Alert, Badge, Button, Skeleton } from '$lib/components/common'
	import Checkbox from '$lib/components/common/checkbox/Checkbox.svelte'
	import { MultiSelection } from '$lib/components/common/table/multiSelection.svelte'
	import SelectableIcon from '$lib/components/common/table/SelectableIcon.svelte'
	import { fromInteractiveChild } from '$lib/components/common/table/rowSelection'
	import SelectionBar from '$lib/components/common/table/SelectionBar.svelte'
	import ToggleButton from '$lib/components/common/toggleButton-v2/ToggleButton.svelte'
	import ToggleButtonGroup from '$lib/components/common/toggleButton-v2/ToggleButtonGroup.svelte'
	import DropdownV2 from '$lib/components/DropdownV2.svelte'
	import TextInput from '$lib/components/text_input/TextInput.svelte'
	import IconedResourceType from '$lib/components/IconedResourceType.svelte'
	import SplitPanesOrColumnOnMobile from '$lib/components/splitPanes/SplitPanesOrColumnOnMobile.svelte'
	import HubScriptsPanel from './HubScriptsPanel.svelte'
	import { listHubIntegrationNames } from '$lib/components/displayNameLoaders'
	import { integrationDisplayName } from '$lib/components/resourceTypeDisplay'
	import { hubBaseUrlStore } from '$lib/stores'
	import type { HubAccess, HubAccessList } from '$lib/gen'
	import { HUB_DEFAULT_KEY, hubLevel } from '$lib/workspaceRoles'
	import { ChevronDown, RotateCcw } from 'lucide-svelte'
	import { twMerge } from 'tailwind-merge'
	import { untrack, type Snippet } from 'svelte'

	interface Props {
		value: HubAccessList
		/** The list as saved, which a row that differs from it shows struck through. */
		saved: HubAccessList
		onchange: (value: HubAccessList) => void
		/** Buttons at the right end of the search line. */
		actions?: Snippet
	}

	let { value, saved, onchange, actions }: Props = $props()

	let hubNames: Set<string> = $state(new Set())
	let loading = $state(true)
	let hubUnavailable = $state(false)
	listHubIntegrationNames()
		.then(
			(names) => (hubNames = new Set(names)),
			() => (hubUnavailable = true)
		)
		.finally(() => (loading = false))

	// A listed integration shows even if the Hub is down or no longer has it. The saved ones come
	// first, and a row does not move while its level changes.
	const all = $derived.by(() => {
		const first = new Set(Object.keys(saved))
		const names = [...first, ...Object.keys(value), ...hubNames]
		return Array.from(new Set(names))
			.filter((name) => name !== HUB_DEFAULT_KEY)
			.map((name) => ({ name, label: integrationDisplayName(name) }))
			.sort(
				(a, b) =>
					Number(first.has(b.name)) - Number(first.has(a.name)) || a.label.localeCompare(b.label)
			)
	})

	const level = (name: string): HubAccess => hubLevel(value, name)
	const savedLevel = (name: string): HubAccess => hubLevel(saved, name)
	const otherLevel = $derived(level(HUB_DEFAULT_KEY))
	const LEVEL_LABELS: Record<HubAccess, string> = { none: 'None', read: 'Read', write: 'Write' }
	const LEVEL_TOOLTIPS: Record<HubAccess, string> = {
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

	// A row picked by hand keeps its level even when it equals the default, so changing the
	// default later leaves it alone; only `useDefault` makes it follow again.
	function put(names: string[], to?: HubAccess) {
		const copy: HubAccessList = { ...value }
		for (const n of names) to === undefined ? delete copy[n] : (copy[n] = to)
		onchange(copy)
	}
	const useDefault = (names: string[]) => put(names)
	const isSet = (name: string) => Object.hasOwn(value, name)

	const changes = $derived.by(() => {
		const names = all.map(({ name }) => name)
		const count = (f: (was: HubAccess, now: HubAccess) => boolean) =>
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
		const levels = all.map(({ name }) => level(name)).filter((l) => l !== 'none')
		const read = levels.filter((l) => l === 'read').length
		return levels.length === 0
			? 'No Hub scripts are allowed'
			: `${levels.length} allowed: ${read} read, ${levels.length - read} write`
	})
	const allShownSelected = $derived(shown.length > 0 && selected.length === shown.length)

	/** The integration whose scripts the side panel lists. */
	let openName: string | undefined = $state()
	// Kept after closing, so the panel still shows it while it slides shut.
	let shownName: string | undefined = $state()
	function togglePanel(name: string) {
		openName = openName === name ? undefined : name
		if (openName) shownName = openName
	}
</script>

{#snippet levelButtons(item: any, onActivate?: (to: HubAccess) => void)}
	{#each ['none', 'read', 'write'] as const as to (to)}
		<ToggleButton
			value={to}
			label={LEVEL_LABELS[to]}
			tooltip={LEVEL_TOOLTIPS[to]}
			small
			{item}
			onActivate={onActivate && (() => onActivate(to))}
		/>
	{/each}
{/snippet}

{#snippet icon(name: string)}
	<div class="shrink-0">
		<IconedResourceType {name} silent height="16px" width="16px" />
	</div>
{/snippet}

<!-- Escape anywhere in the editor, search and default line included, clears a selection and is
     kept from a surrounding modal, which would close on the same press. -->
<!-- svelte-ignore a11y_no_static_element_interactions -->
<div
	class="flex flex-col gap-2"
	onkeydown={(e) => {
		if (e.key === 'Escape' && selection.active) {
			e.preventDefault()
			e.stopPropagation()
			selection.exit()
		}
	}}
>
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

	<div class="flex items-center gap-3 px-3 py-1.5 rounded-md border border-border-light">
		<div class="grow min-w-0 flex flex-col">
			<span class="text-xs font-semibold text-emphasis">Default level</span>
			<span class="text-2xs text-secondary">
				Every integration not set here, including those the Hub adds later
			</span>
		</div>
		{#if otherLevel !== savedLevel(HUB_DEFAULT_KEY)}
			<span class="shrink-0 text-2xs text-secondary" title="Saved value">
				<span class="line-through">{LEVEL_LABELS[savedLevel(HUB_DEFAULT_KEY)]}</span> →
			</span>
		{/if}
		<ToggleButtonGroup
			noWFull
			bind:selected={
				() => otherLevel,
				(v) =>
					v !== otherLevel && put([HUB_DEFAULT_KEY], v === 'none' ? undefined : (v as HubAccess))
			}
		>
			{#snippet children({ item })}
				{@render levelButtons(item)}
			{/snippet}
		</ToggleButtonGroup>
		<!-- Same width as the rows' status column, so the buttons line up. -->
		<div class="w-24 shrink-0 text-right text-2xs text-hint">
			{#if !loading}{all.filter(({ name }) => !isSet(name)).length} follow it{/if}
		</div>
	</div>

	<div
		class="flex h-[clamp(320px,50vh,560px)] rounded-md border border-border-light overflow-hidden"
	>
		<SplitPanesOrColumnOnMobile
			leftPaneMinSize={35}
			rightPaneSize={40}
			rightPaneMinSize={25}
			rightPaneOpened={openName !== undefined}
			right_pane={scriptsPanel}
		>
			{#snippet left_pane()}
				<!-- Clips the selection bar's slide-in, which would otherwise flash the pane's scrollbar. -->
				<div
					class="relative flex flex-col h-full min-w-0 min-h-0 overflow-hidden bg-surface-tertiary"
				>
					{#if !loading}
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
						class="grow min-h-0 overflow-y-auto"
						tabindex={0}
						aria-label="Integrations"
						onkeydown={(e) => {
							if ((e.ctrlKey || e.metaKey) && e.key === 'a') {
								e.preventDefault()
								selection.selectRendered()
							}
						}}
					>
						{#if hubUnavailable}
							<div class="p-3">
								<Alert type="warning" size="xs" title="Couldn't reach the Hub">
									The list of integrations can't be loaded. Only the integrations this role names
									are shown. The role keeps its setting.
								</Alert>
							</div>
						{/if}
						{#if loading}
							<div class="p-3"><Skeleton layout={[[2], 0.5, [2], 0.5, [2]]} /></div>
						{:else}
							<div class="flex flex-col divide-y divide-border-light">
								{#each shown as { name, label } (name)}
									<!-- svelte-ignore a11y_click_events_have_key_events, a11y_no_static_element_interactions -->
									<div
										data-row-selection-key={name}
										class={twMerge(
											'group/row flex items-center gap-3 px-3 py-1.5 hover:bg-surface-hover cursor-pointer',
											(selection.active ? selection.has(name) : openName === name)
												? 'bg-surface-accent-selected'
												: '',
											selection.active ? 'select-none' : ''
										)}
										onclick={(e) => {
											// As on Home: in selection mode the row toggles, but not through its controls.
											// Out of it, the row opens or closes its scripts beside the list.
											if (fromInteractiveChild(e)) return
											if (selection.active) selection.toggle(name, e.shiftKey)
											else togglePanel(name)
										}}
									>
										<SelectableIcon rowSelection={selection.rowSelection(name)}>
											{@render icon(name)}
										</SelectableIcon>
										<div class="grow min-w-0 flex flex-wrap items-center gap-x-2">
											<Button
												variant="subtle"
												unifiedSize="xs"
												btnClasses="px-0 font-semibold text-emphasis hover:bg-transparent"
												aria-expanded={openName === name}
												onclick={(e) => {
													if (selection.active) selection.toggle(name, e.shiftKey)
													else togglePanel(name)
												}}
											>
												<span class="truncate">{label}</span>
											</Button>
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
												bind:selected={
													() => level(name), (v) => v !== level(name) && put([name], v as HubAccess)
												}
											>
												{#snippet children({ item })}
													<!-- The group reports no change for the level already shown, so picking a
											     following row's own level pins it here. -->
													{@render levelButtons(item, (to) => {
														if (!isSet(name) && to === level(name)) put([name], to)
													})}
												{/snippet}
											</ToggleButtonGroup>
										</div>
										<div class="flex items-center justify-end gap-1 w-24 shrink-0">
											{#if isSet(name)}
												<Badge color="blue" verySmall>Set here</Badge>
												<Button
													variant="subtle"
													unifiedSize="xs"
													iconOnly
													startIcon={{ icon: RotateCcw }}
													title="Use the default level"
													aria-label="Use the default level"
													onclick={() => useDefault([name])}
												/>
											{:else}
												<span class="text-2xs text-hint">Default</span>
											{/if}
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
									{@render levelButtons(item, (to) => put(selected, to))}
								{/snippet}
							</ToggleButtonGroup>
							<Button
								variant="subtle"
								unifiedSize="sm"
								startIcon={{ icon: RotateCcw }}
								disabled={!selected.some(isSet)}
								onclick={() => useDefault(selected)}
							>
								Use default
							</Button>
						</SelectionBar>
					{/if}
				</div>
			{/snippet}
		</SplitPanesOrColumnOnMobile>
	</div>

	<!-- Without the Hub's list the counts would miss the integrations the role does not name. -->
	{#if !hubUnavailable}
		<span class="text-xs text-secondary">
			{summary}{#if changes !== ''}. <span class="font-semibold text-emphasis">{changes}</span>{/if}
		</span>
	{/if}
</div>

{#snippet scriptsPanel()}
	<!-- Keyed so each integration starts with an empty search. -->
	{#key shownName}
		{#if shownName !== undefined}
			<HubScriptsPanel
				name={shownName}
				level={level(shownName)}
				followsDefault={!isSet(shownName)}
				page={hubNames.has(shownName) && `${$hubBaseUrlStore}/integrations/${shownName}`}
				onclose={() => (openName = undefined)}
			/>
		{/if}
	{/key}
{/snippet}
