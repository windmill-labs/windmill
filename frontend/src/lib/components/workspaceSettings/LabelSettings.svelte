<script lang="ts">
	import Button from '$lib/components/common/button/Button.svelte'
	import Skeleton from '$lib/components/common/skeleton/Skeleton.svelte'
	import Popover from '$lib/components/meltComponents/Popover.svelte'
	import SettingsPageHeader from '$lib/components/settings/SettingsPageHeader.svelte'
	import LabelBadge from '$lib/components/labels/LabelBadge.svelte'
	import LabelForm from '$lib/components/labels/LabelForm.svelte'
	import LabelGroupForm from '$lib/components/labels/LabelGroupForm.svelte'
	import { labelIconClass } from '$lib/components/labels/labelColors'
	import { labelCache, labelSections, loadLabelRegistry } from '$lib/components/labels/labelStore'
	import { workspaceStore } from '$lib/stores'
	import { sectionHeaderProps } from './workspaceSettings'
	import { Plus, Tags } from 'lucide-svelte'

	let registry = $derived($workspaceStore ? $labelCache[$workspaceStore] : undefined)
	let sections = $derived(registry ? labelSections(registry.labels, registry.groups) : undefined)
	let hasGroups = $derived((registry?.groups.length ?? 0) > 0)
	let newLabelBox: HTMLDivElement | undefined = $state()
	let newGroupBox: HTMLDivElement | undefined = $state()
	const labelBoxes: Record<string, HTMLDivElement | undefined> = {}
	const groupBoxes: Record<string, HTMLDivElement | undefined> = {}

	// Melt focuses `openFocus` once a dropdown is open and in its portal, a move that blurs
	// anything focused before; left unset, it focuses the trigger, and Tab then walks the whole
	// page before it reaches the form. `:not(:disabled)` skips an existing label's name field.
	function firstField(box: HTMLElement | undefined): HTMLElement | null {
		return box?.querySelector<HTMLElement>('input:not(:disabled)') ?? null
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
		<Popover
			placement="bottom-end"
			usePointerDownOutside
			disableFocusTrap
			closeOnOtherPopoverOpen
			openFocus={() => firstField(newGroupBox)}
			contentClasses="p-3"
			triggerAttrs={{ 'aria-label': 'New group' }}
		>
			{#snippet trigger()}
				<Button variant="default" unifiedSize="sm" startIcon={{ icon: Plus }} nonCaptureEvent>
					New group
				</Button>
			{/snippet}
			{#snippet content({ close })}
				<div class="w-80" bind:this={newGroupBox}>
					<LabelGroupForm workspace={$workspaceStore} onDone={() => close()} />
				</div>
			{/snippet}
		</Popover>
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
					<div class="group/header flex flex-row items-center gap-2 min-w-0">
						<Tags size={14} class="shrink-0 {labelIconClass(group.color)}" />
						<span class="text-xs font-semibold text-emphasis truncate">{group.name}</span>
						<!-- Its form renders outside the header, so the button stays shown while it is open. -->
						<Popover
							placement="bottom-start"
							usePointerDownOutside
							disableFocusTrap
							closeOnOtherPopoverOpen
							openFocus={() => firstField(groupBoxes[group.name])}
							contentClasses="p-3"
							class="opacity-0 transition-opacity group-hover/header:opacity-100 focus-visible:opacity-100 data-[state=open]:opacity-100 [@media(hover:none)]:opacity-100"
							triggerAttrs={{ 'aria-label': `Edit group ${group.name}` }}
						>
							{#snippet trigger()}
								<Button variant="default" unifiedSize="xs" nonCaptureEvent>Edit group</Button>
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
				{:else if hasGroups}
					<span class="text-xs text-secondary">No group</span>
				{/if}
				<div class="flex flex-row flex-wrap items-center gap-1.5 {hasGroups ? 'pl-4' : ''}">
					{#each section.labels as label (label.name)}
						<Popover
							placement="bottom-start"
							usePointerDownOutside
							disableFocusTrap
							closeOnOtherPopoverOpen
							openFocus={() => firstField(labelBoxes[label.name])}
							contentClasses="p-3"
							class="rounded-md"
							triggerAttrs={{ 'aria-label': `Edit label ${label.name}` }}
						>
							{#snippet trigger()}
								<LabelBadge
									label={label.name}
									workspace={$workspaceStore}
									title="Edit {label.name}"
								/>
							{/snippet}
							{#snippet content({ close })}
								<div class="w-72" bind:this={labelBoxes[label.name]}>
									<LabelForm workspace={$workspaceStore} existing={label} onSaved={() => close()} />
								</div>
							{/snippet}
						</Popover>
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
