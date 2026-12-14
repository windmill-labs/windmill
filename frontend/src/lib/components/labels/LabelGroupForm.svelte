<script lang="ts">
	import Button from '$lib/components/common/button/Button.svelte'
	import Checkbox from '$lib/components/common/checkbox/Checkbox.svelte'
	import TextInput from '$lib/components/text_input/TextInput.svelte'
	import ColorSwatchGrid from '$lib/components/common/colorPicker/ColorSwatchGrid.svelte'
	import { sendUserToast } from '$lib/toast'
	import type { LabelColor, LabelGroup } from '$lib/gen'
	import { Tag } from 'lucide-svelte'
	import { get } from 'svelte/store'
	import { LABEL_COLORS, LABEL_COLOR_SWATCHES, labelIconClass } from './labelColors'
	import {
		deleteLabelGroup,
		isExistingGroupName,
		labelCache,
		labelColorOf,
		saveLabelGroup
	} from './labelStore'

	interface Props {
		/** The workspace the group belongs to — not necessarily the one being navigated. */
		workspace: string | undefined
		/** The group being edited. Absent means the form creates one. */
		existing?: LabelGroup
		/** The group was saved or deleted. */
		onDone?: () => void
	}

	let { workspace, existing, onDone }: Props = $props()

	// The form is remounted for every group it opens on, so the registry is read once: a save
	// compares the ticks against the members it started from to tell which labels moved.
	const registry = workspace ? get(labelCache)[workspace] : undefined
	const initialMembers: string[] = existing
		? (registry?.labels ?? []).filter((l) => l.group === existing.name).map((l) => l.name)
		: []

	let name = $state(existing?.name ?? '')
	let color: LabelColor | undefined = $state(existing ? existing.color : unusedColor())
	let members: string[] = $state([...initialMembers])
	let search = $state('')
	let saving = $state(false)
	let confirmingDelete = $state(false)

	let trimmedName = $derived(String(name).trim())
	let groups = $derived(workspace ? ($labelCache[workspace]?.groups ?? []) : [])
	let labels = $derived(workspace ? ($labelCache[workspace]?.labels ?? []) : [])
	let searchable = $derived(labels.length > 8)
	let trimmedSearch = $derived(String(search).trim())
	let shownLabels = $derived(
		searchable
			? labels.filter((l) => l.name.toLowerCase().includes(trimmedSearch.toLowerCase()))
			: labels
	)
	let nameTaken = $derived(
		trimmedName !== existing?.name && isExistingGroupName(groups, trimmedName)
	)
	let canSave = $derived(trimmedName !== '' && !nameTaken)

	// A label ticked into a group gives up its own color for the group's, so a new group starts
	// on a color no other group uses rather than on none.
	function unusedColor(): LabelColor {
		const used = new Set((registry?.groups ?? []).map((g) => g.color))
		return LABEL_COLORS.find((c) => c !== 'gray' && !used.has(c)) ?? LABEL_COLORS[0]
	}

	// What the label will show once saved: a label already in the group keeps its own color,
	// one ticked into it takes the group's, an unticked one stays as it is.
	function previewColor(label: { name: string; color?: LabelColor }): LabelColor | undefined {
		if (!members.includes(label.name)) {
			return labelColorOf($labelCache, workspace, label.name)
		}
		return (initialMembers.includes(label.name) ? label.color : undefined) ?? color
	}

	function toggle(label: string) {
		members = members.includes(label) ? members.filter((m) => m !== label) : [...members, label]
	}

	async function save() {
		if (!workspace || !canSave) {
			return
		}
		saving = true
		try {
			await saveLabelGroup(
				workspace,
				{ previousName: existing?.name, name: trimmedName, color },
				{
					added: members.filter((m) => !initialMembers.includes(m)),
					removed: initialMembers.filter((m) => !members.includes(m))
				}
			)
			onDone?.()
		} catch (err) {
			sendUserToast(`Could not save group ${trimmedName}: ${err}`, true)
		} finally {
			saving = false
		}
	}

	async function remove() {
		if (!workspace || !existing) {
			return
		}
		saving = true
		try {
			await deleteLabelGroup(workspace, existing.name)
			onDone?.()
		} catch (err) {
			sendUserToast(`Could not delete group ${existing.name}: ${err}`, true)
		} finally {
			saving = false
		}
	}
</script>

<div class="flex flex-col gap-4">
	<div class="flex flex-col gap-1">
		<span class="text-xs text-secondary">Name</span>
		<TextInput
			bind:value={name}
			size="sm"
			error={nameTaken}
			inputProps={{
				placeholder: 'Group name',
				maxlength: 50,
				onkeydown: (e: KeyboardEvent) => {
					if (e.key === 'Enter') {
						e.preventDefault()
						save()
					}
				}
			}}
		/>
		{#if nameTaken}
			<span class="text-2xs text-red-600 dark:text-red-400">
				A group named {trimmedName} already exists.
			</span>
		{/if}
	</div>
	<div class="flex flex-col gap-2">
		<div class="flex flex-row items-center justify-between gap-2">
			<span class="text-xs text-secondary">Color</span>
			{#if color != undefined}
				<Button variant="subtle" unifiedSize="2xs" onClick={() => (color = undefined)}>
					No color
				</Button>
			{/if}
		</div>
		<ColorSwatchGrid
			colors={LABEL_COLORS}
			swatches={LABEL_COLOR_SWATCHES}
			selected={color}
			onSelect={(c) => (color = c)}
		/>
		<span class="text-2xs text-hint">A label of the group without a color of its own uses it.</span>
	</div>
	<div class="flex flex-col gap-1">
		<span class="text-xs text-secondary">Labels</span>
		{#if labels.length > 0}
			{#if searchable}
				<TextInput
					bind:value={search}
					size="sm"
					inputProps={{ placeholder: 'Search labels', 'aria-label': 'Search labels' }}
				/>
			{/if}
			<div class="flex flex-col max-h-48 overflow-y-auto border rounded-md py-1">
				{#each shownLabels as label (label.name)}
					{@const elsewhere =
						label.group != undefined && label.group !== existing?.name ? label.group : undefined}
					<label
						class="flex flex-row items-center gap-2 px-2 py-1 text-xs text-primary cursor-pointer hover:bg-surface-hover"
					>
						<Checkbox checked={members.includes(label.name)} onChange={() => toggle(label.name)} />
						<Tag size={12} class="shrink-0 {labelIconClass(previewColor(label))}" />
						<span class="truncate">{label.name}</span>
						{#if elsewhere}
							<span class="ml-auto shrink-0 text-2xs text-hint">in {elsewhere}</span>
						{/if}
					</label>
				{:else}
					<span class="px-2 py-1 text-xs text-hint">No label matches {trimmedSearch}.</span>
				{/each}
			</div>
			<span class="text-2xs text-hint">
				An item takes one label of the group. A label ticked here leaves the group it was in.
			</span>
		{:else}
			<span class="text-2xs text-hint">No label yet.</span>
		{/if}
	</div>
	<div class="flex flex-row items-center gap-2 {existing ? 'justify-between' : 'justify-end'}">
		{#if existing}
			{#if confirmingDelete}
				<div class="flex flex-row items-center gap-2 min-w-0">
					<Button variant="default" destructive unifiedSize="sm" loading={saving} onClick={remove}>
						Delete
					</Button>
					<span class="text-2xs text-secondary">Its labels stay, without a group.</span>
				</div>
			{:else}
				<Button
					variant="default"
					destructive
					unifiedSize="sm"
					onClick={() => (confirmingDelete = true)}
				>
					Delete group
				</Button>
			{/if}
		{/if}
		<Button variant="accent" unifiedSize="sm" disabled={!canSave} loading={saving} onClick={save}>
			{existing ? 'Save' : 'Create group'}
		</Button>
	</div>
</div>
