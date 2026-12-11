<script lang="ts">
	import Button from '$lib/components/common/button/Button.svelte'
	import TextInput from '$lib/components/text_input/TextInput.svelte'
	import ColorSwatchGrid from '$lib/components/common/colorPicker/ColorSwatchGrid.svelte'
	import ToggleButton from '$lib/components/common/toggleButton-v2/ToggleButton.svelte'
	import ToggleButtonGroup from '$lib/components/common/toggleButton-v2/ToggleButtonGroup.svelte'
	import { sendUserToast } from '$lib/toast'
	import type { Label, LabelColor } from '$lib/gen'
	import { ArrowLeft } from 'lucide-svelte'
	import LabelGroupField from './LabelGroupField.svelte'
	import { LABEL_COLORS, LABEL_COLOR_SWATCHES } from './labelColors'
	import { isExistingGroupName, labelCache, saveLabel, saveLabelGroup } from './labelStore'

	interface Props {
		/** The workspace the label belongs to — not necessarily the one being navigated. */
		workspace: string | undefined
		/** The label being edited. Absent means the form creates one. */
		existing?: Label
		/** Prefills the name of a new label, e.g. with what was typed in the picker. */
		initialName?: string
		/** The name that was saved, so a caller can attach the label to the item it is editing. */
		onSaved?: (name: string) => void
		/** Renders the header with a back arrow. Absent means the surface has its own chrome. */
		onBack?: () => void
	}

	let { workspace, existing, initialName = '', onSaved, onBack }: Props = $props()

	let name = $state(existing?.name ?? initialName)
	let group: string | undefined = $state(existing?.group)
	// Set while the form names a group that does not exist yet; saving the label creates it.
	let newGroup: string | undefined = $state()
	// Which color the palette sets while the label is in a group. Only a label already in its
	// group with a color of its own opens on that color; any other follows the group.
	let colorScope: 'group' | 'own' = $state(
		existing?.group != undefined && existing.color != undefined ? 'own' : 'group'
	)
	let ownColor: LabelColor | undefined = $state(existing?.color)
	// Save writes the group's color only when it was picked here, never the registry's read
	// back: a form opened before the registry loaded would otherwise clear it.
	let groupColorEdit: LabelColor | undefined = $state()
	let saving = $state(false)

	let trimmedName = $derived(String(name).trim())
	// An existing label's name is its key verbatim: trimmed, it would name another label.
	let savedName = $derived(existing?.name ?? trimmedName)
	let groups = $derived(workspace ? ($labelCache[workspace]?.groups ?? []) : [])
	let grouped = $derived(newGroup != undefined || group != undefined)
	let chosenGroup = $derived(newGroup != undefined ? newGroup.trim() || undefined : group)
	let newGroupTaken = $derived(isExistingGroupName(groups, newGroup))
	let groupColor = $derived(
		groupColorEdit ??
			(newGroup != undefined ? undefined : groups.find((g) => g.name === group)?.color)
	)
	let editsGroupColor = $derived(grouped && colorScope === 'group')
	// A new label saved with neither a color nor a group would write nothing, so an ungrouped
	// new label falls back to the color uncolored labels already render as.
	let labelColor: LabelColor | undefined = $derived(
		grouped
			? colorScope === 'own'
				? ownColor
				: undefined
			: (ownColor ?? (existing ? undefined : 'blue'))
	)
	let canSave = $derived(
		trimmedName != '' && (newGroup == undefined || (chosenGroup != undefined && !newGroupTaken))
	)

	function pickColorScope(scope: 'group' | 'own') {
		colorScope = scope
		// Starts on the color the label shows, so the switch alone changes nothing.
		if (scope === 'own') {
			ownColor ??= groupColor ?? 'blue'
		}
	}

	function pickColor(value: LabelColor) {
		if (editsGroupColor) {
			groupColorEdit = value
		} else {
			ownColor = value
		}
	}

	async function save() {
		if (!workspace || !canSave) {
			return
		}
		saving = true
		try {
			const current = groups.find((g) => g.name === chosenGroup)
			if (newGroup != undefined && chosenGroup != undefined && current == undefined) {
				await saveLabelGroup(
					workspace,
					{ name: chosenGroup, color: groupColorEdit },
					{ added: [], removed: [] }
				)
			} else if (current && groupColorEdit != undefined && groupColorEdit !== current.color) {
				await saveLabelGroup(
					workspace,
					{ previousName: current.name, name: current.name, color: groupColorEdit },
					{ added: [], removed: [] }
				)
			}
			await saveLabel(workspace, savedName, { color: labelColor, group: chosenGroup })
			onSaved?.(savedName)
		} catch (err) {
			sendUserToast(`Could not save label ${savedName}: ${err}`, true)
		} finally {
			saving = false
		}
	}
</script>

<div class="flex flex-col gap-3">
	{#if onBack}
		<div class="flex flex-row items-center gap-1">
			<Button
				variant="subtle"
				unifiedSize="2xs"
				startIcon={{ icon: ArrowLeft }}
				iconOnly
				aria-label="Back to labels"
				onClick={onBack}
			/>
			<span class="text-xs font-semibold text-emphasis">
				{existing ? 'Edit label' : 'New label'}
			</span>
		</div>
	{/if}
	<div class="flex flex-col gap-1">
		<span class="text-xs text-secondary">Name</span>
		<TextInput
			bind:value={name}
			size="sm"
			inputProps={{
				placeholder: 'Label name',
				// A label's name is the key of every `labels[]` entry that carries it and
				// nothing rewrites those arrays, so an existing label's name is fixed.
				disabled: existing != undefined,
				maxlength: 50,
				onkeydown: (e: KeyboardEvent) => {
					if (e.key === 'Enter') {
						e.preventDefault()
						save()
					}
				}
			}}
		/>
		{#if existing}
			<span class="text-2xs text-hint">To rename a label, edit the items that carry it.</span>
		{/if}
	</div>
	<div class="flex flex-col gap-1">
		<span class="text-xs text-secondary">Group</span>
		<LabelGroupField
			{workspace}
			bind:group
			bind:newGroup
			dotColor={groupColor}
			createHint="Saving the label creates the group."
			onSubmit={save}
			onChange={() => (groupColorEdit = undefined)}
		/>
	</div>
	<div class="flex flex-col gap-2">
		<span class="text-xs text-secondary">Color</span>
		{#if grouped}
			<ToggleButtonGroup selected={colorScope} onSelected={pickColorScope}>
				{#snippet children({ item })}
					<ToggleButton value="group" label="Group color" size="sm" {item} />
					<ToggleButton value="own" label="Own color" size="sm" {item} />
				{/snippet}
			</ToggleButtonGroup>
		{/if}
		<ColorSwatchGrid
			colors={LABEL_COLORS}
			swatches={LABEL_COLOR_SWATCHES}
			selected={editsGroupColor ? groupColor : labelColor}
			onSelect={pickColor}
		/>
	</div>
	<div class="flex flex-row justify-end">
		<Button variant="accent" unifiedSize="sm" disabled={!canSave} loading={saving} onClick={save}>
			Save
		</Button>
	</div>
</div>
