<script lang="ts">
	import Button from '$lib/components/common/button/Button.svelte'
	import Skeleton from '$lib/components/common/skeleton/Skeleton.svelte'
	import Popover from '$lib/components/meltComponents/Popover.svelte'
	import SettingsPageHeader from '$lib/components/settings/SettingsPageHeader.svelte'
	import LabelBadge from '$lib/components/labels/LabelBadge.svelte'
	import LabelForm from '$lib/components/labels/LabelForm.svelte'
	import LabelGroupForm from '$lib/components/labels/LabelGroupForm.svelte'
	import LabelMoveForm from '$lib/components/labels/LabelMoveForm.svelte'
	import { LABEL_COLOR_SWATCHES } from '$lib/components/labels/labelColors'
	import { labelCache, labelSections, loadLabelRegistry } from '$lib/components/labels/labelStore'
	import { workspaceStore } from '$lib/stores'
	import { sectionHeaderProps } from './workspaceSettings'
	import { Check, Plus } from 'lucide-svelte'

	// A group's Edit shows while its header is hovered or focused, and while its dropdown is
	// open. It overhangs the header, so the header keeps the height of the group's name.
	const revealOnHover =
		'inline-flex -my-1 opacity-0 transition-opacity duration-100 group-hover/row:opacity-100 group-has-[:focus-visible]/row:opacity-100 has-[[aria-expanded=true]]:opacity-100'

	let registry = $derived($workspaceStore ? $labelCache[$workspaceStore] : undefined)
	let sections = $derived(registry ? labelSections(registry.labels, registry.groups) : undefined)
	let hasGroups = $derived((registry?.groups.length ?? 0) > 0)
	// While on, a click on a label ticks it for a move instead of opening its edit.
	let selecting = $state(false)
	let selected: string[] = $state([])
	let newLabelBox: HTMLDivElement | undefined = $state()
	let moveBox: HTMLDivElement | undefined = $state()
	const labelBoxes: Record<string, HTMLDivElement | undefined> = {}
	const groupBoxes: Record<string, HTMLDivElement | undefined> = {}

	// Melt focuses `openFocus` once a dropdown is open and in its portal, a move that blurs
	// anything focused before; left unset, it focuses the trigger, and Tab then walks the whole
	// page before it reaches the form. `:not(:disabled)` skips an existing label's name field.
	function firstField(box: HTMLElement | undefined): HTMLElement | null {
		return box?.querySelector<HTMLElement>('input:not(:disabled)') ?? null
	}

	function toggle(name: string) {
		selected = selected.includes(name) ? selected.filter((n) => n !== name) : [...selected, name]
	}

	function stopSelecting() {
		selecting = false
		selected = []
	}

	// Refetches even when cached: labels appear whenever someone types one onto an item.
	$effect(() => {
		const workspace = $workspaceStore
		if (workspace) {
			loadLabelRegistry(workspace, true)
		}
	})
</script>

<!-- Every form opens in a dropdown whose group select renders its list in a `.dropdown-portal`,
     outside the dropdown: `usePointerDownOutside` counts a click there as inside, and a focus
     trap would pull focus back out of the list. -->
<SettingsPageHeader {...sectionHeaderProps('labels')}>
	{#snippet actions()}
		{#if !selecting}
			<Button
				variant="default"
				unifiedSize="sm"
				disabled={(registry?.labels.length ?? 0) === 0}
				onClick={() => (selecting = true)}
			>
				Select
			</Button>
		{/if}
		<Popover
			placement="bottom-end"
			usePointerDownOutside
			disableFocusTrap
			closeOnOtherPopoverOpen
			openFocus={() => firstField(newLabelBox)}
			contentClasses="p-3"
			triggerAttrs={{ 'aria-label': 'New label' }}
		>
			{#snippet trigger()}
				<Button variant="accent" unifiedSize="sm" startIcon={{ icon: Plus }} nonCaptureEvent>
					New label
				</Button>
			{/snippet}
			{#snippet content({ close })}
				<div class="w-72" bind:this={newLabelBox}>
					<LabelForm workspace={$workspaceStore} onSaved={() => close()} />
				</div>
			{/snippet}
		</Popover>
	{/snippet}
</SettingsPageHeader>

{#if sections == undefined}
	<Skeleton layout={[[2], 1, [2], 1, [2]]} />
{:else if sections.length === 0}
	<p class="text-sm text-secondary">
		No labels yet. Create one here, or add one to a script, flow, app, resource, variable, schedule
		or folder.
	</p>
{:else}
	<div class="flex flex-col gap-5">
		{#each sections as section (section.group?.name ?? '')}
			<div class="flex flex-col gap-2">
				{#if section.group}
					{@const group = section.group}
					<div class="group/row flex flex-row items-center gap-2 min-w-0">
						<span
							class="block w-2.5 h-2.5 rounded-full shrink-0 {group.color
								? LABEL_COLOR_SWATCHES[group.color]
								: 'border border-gray-400'}"
						></span>
						<span class="text-xs font-semibold text-emphasis truncate">{group.name}</span>
						<div class={revealOnHover}>
							<Popover
								placement="bottom-start"
								usePointerDownOutside
								disableFocusTrap
								closeOnOtherPopoverOpen
								openFocus={() => firstField(groupBoxes[group.name])}
								contentClasses="p-3"
								triggerAttrs={{ 'aria-label': `Edit group ${group.name}` }}
							>
								{#snippet trigger()}
									<Button variant="subtle" unifiedSize="sm" nonCaptureEvent>Edit</Button>
								{/snippet}
								{#snippet content({ close })}
									<div class="w-80" bind:this={groupBoxes[group.name]}>
										<LabelGroupForm
											workspace={$workspaceStore}
											existing={group}
											onDone={() => close()}
										/>
									</div>
								{/snippet}
							</Popover>
						</div>
					</div>
				{:else if hasGroups}
					<span class="text-xs font-semibold text-secondary">No group</span>
				{/if}
				<div class="flex flex-row flex-wrap items-center gap-1.5 {hasGroups ? 'pl-4' : ''}">
					{#each section.labels as label (label.name)}
						{#if selecting}
							{@const ticked = selected.includes(label.name)}
							<LabelBadge
								label={label.name}
								workspace={$workspaceStore}
								clickable
								selected={ticked}
								title={ticked ? `Deselect ${label.name}` : `Select ${label.name}`}
								onclick={() => toggle(label.name)}
							>
								{#if ticked}
									<Check size={10} class="shrink-0" />
								{/if}
							</LabelBadge>
						{:else}
							<Popover
								placement="bottom-start"
								usePointerDownOutside
								disableFocusTrap
								closeOnOtherPopoverOpen
								openFocus={() => firstField(labelBoxes[label.name])}
								contentClasses="p-3"
								class="rounded-md transition-opacity hover:opacity-80"
								triggerAttrs={{ 'aria-label': `Edit label ${label.name}` }}
							>
								{#snippet trigger()}
									<LabelBadge label={label.name} workspace={$workspaceStore} />
								{/snippet}
								{#snippet content({ close })}
									<div class="w-72" bind:this={labelBoxes[label.name]}>
										<LabelForm
											workspace={$workspaceStore}
											existing={label}
											onSaved={() => close()}
										/>
									</div>
								{/snippet}
							</Popover>
						{/if}
					{:else}
						<span class="text-2xs text-hint">
							No label in this group yet. Edit the group to add some.
						</span>
					{/each}
				</div>
			</div>
		{/each}
	</div>
{/if}

{#if selecting}
	<div class="fixed bottom-6 inset-x-0 z-40 flex justify-center pointer-events-none">
		<div
			class="pointer-events-auto flex items-center gap-2 rounded-md border bg-surface px-3 py-2 shadow-lg"
		>
			<span class="text-xs font-semibold text-emphasis whitespace-nowrap">
				{selected.length} selected
			</span>
			<div class="h-4 border-l"></div>
			<Popover
				placement="top"
				usePointerDownOutside
				disableFocusTrap
				closeOnOtherPopoverOpen
				openFocus={() => firstField(moveBox)}
				contentClasses="p-3"
				disabled={selected.length === 0}
				triggerAttrs={{ 'aria-label': 'Move to group' }}
			>
				{#snippet trigger()}
					<Button
						variant="subtle"
						unifiedSize="sm"
						disabled={selected.length === 0}
						nonCaptureEvent
					>
						Move to group
					</Button>
				{/snippet}
				{#snippet content({ close })}
					<div class="w-72" bind:this={moveBox}>
						<LabelMoveForm
							workspace={$workspaceStore}
							labels={selected}
							onMoved={() => {
								close()
								selected = []
							}}
						/>
					</div>
				{/snippet}
			</Popover>
			<Button variant="subtle" unifiedSize="sm" onClick={stopSelecting}>Done</Button>
		</div>
	</div>
{/if}
