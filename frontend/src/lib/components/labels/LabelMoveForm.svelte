<script lang="ts">
	import Button from '$lib/components/common/button/Button.svelte'
	import ColorSwatchGrid from '$lib/components/common/colorPicker/ColorSwatchGrid.svelte'
	import { sendUserToast } from '$lib/toast'
	import type { LabelColor } from '$lib/gen'
	import LabelGroupField from './LabelGroupField.svelte'
	import { LABEL_COLORS, LABEL_COLOR_SWATCHES } from './labelColors'
	import { isExistingGroupName, labelCache, saveLabelGroup } from './labelStore'

	interface Props {
		/** The workspace the labels belong to — not necessarily the one being navigated. */
		workspace: string | undefined
		/** The names of the labels to move. */
		labels: string[]
		/** The labels were moved. */
		onMoved?: () => void
	}

	let { workspace, labels, onMoved }: Props = $props()

	let group: string | undefined = $state()
	// Set while the form names a group that does not exist yet; moving creates it.
	let newGroup: string | undefined = $state()
	let colorEdit: LabelColor | undefined = $state()
	let saving = $state(false)

	let registry = $derived(workspace ? $labelCache[workspace] : undefined)
	let groups = $derived(registry?.groups ?? [])
	let grouped = $derived(newGroup != undefined || group != undefined)
	let chosenGroup = $derived(newGroup != undefined ? newGroup.trim() || undefined : group)
	let newGroupTaken = $derived(isExistingGroupName(groups, newGroup))
	let groupColor = $derived(
		colorEdit ?? (newGroup != undefined ? undefined : groups.find((g) => g.name === group)?.color)
	)

	async function move() {
		if (!workspace || chosenGroup == undefined || newGroupTaken || labels.length === 0) {
			return
		}
		saving = true
		try {
			const current = groups.find((g) => g.name === chosenGroup)
			await saveLabelGroup(
				workspace,
				{ previousName: current?.name, name: chosenGroup, color: colorEdit ?? current?.color },
				{ added: labels.filter((l) => registry?.groupOf[l] !== chosenGroup), removed: [] }
			)
			onMoved?.()
		} catch (err) {
			sendUserToast(`Could not move the labels to ${chosenGroup}: ${err}`, true)
		} finally {
			saving = false
		}
	}
</script>

<div class="flex flex-col gap-3">
	<div class="flex flex-col gap-1">
		<span class="text-xs text-secondary">Group</span>
		<LabelGroupField
			{workspace}
			bind:group
			bind:newGroup
			dotColor={groupColor}
			createHint="Moving creates the group."
			onSubmit={move}
			onChange={() => (colorEdit = undefined)}
		/>
	</div>
	{#if grouped}
		<div class="flex flex-col gap-2">
			<span class="text-xs text-secondary">Group color</span>
			<ColorSwatchGrid
				colors={LABEL_COLORS}
				swatches={LABEL_COLOR_SWATCHES}
				selected={groupColor}
				onSelect={(c) => (colorEdit = c)}
			/>
		</div>
	{/if}
	<div class="flex flex-row justify-end">
		<Button
			variant="accent"
			unifiedSize="sm"
			disabled={chosenGroup == undefined || newGroupTaken || labels.length === 0}
			loading={saving}
			onClick={move}
		>
			Move {labels.length}
			{labels.length === 1 ? 'label' : 'labels'}
		</Button>
	</div>
</div>
