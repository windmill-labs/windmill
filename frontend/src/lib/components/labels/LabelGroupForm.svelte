<script lang="ts">
	import Badge from '$lib/components/common/badge/Badge.svelte'
	import Button from '$lib/components/common/button/Button.svelte'
	import TextInput from '$lib/components/text_input/TextInput.svelte'
	import ColorSwatchGrid from '$lib/components/common/colorPicker/ColorSwatchGrid.svelte'
	import { sendUserToast } from '$lib/toast'
	import type { LabelColor, LabelGroup } from '$lib/gen'
	import { Check } from 'lucide-svelte'
	import { get } from 'svelte/store'
	import { LABEL_COLORS, LABEL_COLOR_SWATCHES, labelBadgeColor } from './labelColors'
	import { deleteLabelGroup, labelCache, saveLabelGroup } from './labelStore'

	interface Props {
		/** The workspace the group belongs to — not necessarily the one being navigated. */
		workspace: string | undefined
		/** The group being edited. Groups are created from the label form, by naming a new one. */
		existing: LabelGroup
		/** The group was saved or deleted. */
		onDone?: () => void
	}

	let { workspace, existing, onDone }: Props = $props()

	// The form is remounted for every group it opens on, so the members it starts from
	// are read once: a save compares against them to tell which labels moved.
	const initialMembers: string[] = (workspace ? (get(labelCache)[workspace]?.labels ?? []) : [])
		.filter((l) => l.group === existing.name)
		.map((l) => l.name)

	let name = $state(existing.name)
	let color: LabelColor | undefined = $state(existing.color)
	let members: string[] = $state([...initialMembers])
	let saving = $state(false)
	let confirmingDelete = $state(false)

	let trimmedName = $derived(String(name).trim())
	// A label of another group is moved from its own form, so a group never takes one
	// from another without the user seeing where it came from.
	let candidates = $derived(
		(workspace ? ($labelCache[workspace]?.labels ?? []) : []).filter(
			(l) => l.group == undefined || l.group === existing.name
		)
	)

	function toggle(label: string) {
		members = members.includes(label) ? members.filter((m) => m !== label) : [...members, label]
	}

	async function save() {
		if (!workspace || !trimmedName) {
			return
		}
		saving = true
		try {
			await saveLabelGroup(
				workspace,
				{ previousName: existing.name, name: trimmedName, color },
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
		if (!workspace) {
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
	<div class="flex flex-col gap-2">
		<span class="text-xs text-secondary">Labels</span>
		{#if candidates.length > 0}
			<div class="flex flex-row flex-wrap gap-1 max-h-40 overflow-y-auto">
				{#each candidates as label (label.name)}
					{@const member = members.includes(label.name)}
					<Badge
						clickable
						small
						color={member
							? labelBadgeColor(
									(initialMembers.includes(label.name) ? label.color : undefined) ?? color
								)
							: 'transparent'}
						aria-pressed={member}
						title={member
							? `Take ${label.name} out of the group`
							: `Add ${label.name} to the group`}
						class="px-1.5"
						onclick={() => toggle(label.name)}
					>
						{#if member}
							<Check size={10} class="shrink-0" />
						{/if}
						{label.name}
					</Badge>
				{/each}
			</div>
			<span class="text-2xs text-hint">
				An item takes one label of the group: adding one to an item takes the other off.
			</span>
		{:else}
			<span class="text-2xs text-hint">
				No label to add. Labels of other groups are moved from their own settings.
			</span>
		{/if}
	</div>
	<div class="flex flex-row justify-between items-center gap-2">
		{#if confirmingDelete}
			<div class="flex flex-row items-center gap-2 min-w-0">
				<Button variant="default" destructive unifiedSize="sm" loading={saving} onClick={remove}>
					Delete
				</Button>
				<span class="text-2xs text-secondary">Its labels stay, without a group.</span>
			</div>
		{:else}
			<Button variant="subtle" unifiedSize="sm" onClick={() => (confirmingDelete = true)}>
				Delete group
			</Button>
		{/if}
		<Button
			variant="accent"
			unifiedSize="sm"
			disabled={!trimmedName}
			loading={saving}
			onClick={save}
		>
			Save
		</Button>
	</div>
</div>
