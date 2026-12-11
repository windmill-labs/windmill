<script lang="ts">
	import Button from '$lib/components/common/button/Button.svelte'
	import TextInput from '$lib/components/text_input/TextInput.svelte'
	import Select from '$lib/components/select/Select.svelte'
	import type { LabelColor } from '$lib/gen'
	import { ChevronDown, Plus, X } from 'lucide-svelte'
	import { keydownHere } from './keydownHere'
	import { LABEL_COLOR_SWATCHES } from './labelColors'
	import { isExistingGroupName, labelCache } from './labelStore'

	interface Props {
		/** The workspace the groups belong to — not necessarily the one being navigated. */
		workspace: string | undefined
		/** The existing group picked. Absent means no group. */
		group?: string
		/** The name typed for a group that does not exist yet. Absent while picking an existing one. */
		newGroup?: string
		/** The color the picked group's dot shows, with any change the caller has not saved yet. */
		dotColor: LabelColor | undefined
		/** What creates a new group, e.g. "Saving the label creates the group." */
		createHint: string
		/** Enter in the new group's name. */
		onSubmit: () => void
		/** The choice changed: another group, a new one, or back to the existing ones. */
		onChange?: () => void
	}

	let {
		workspace,
		group = $bindable(),
		newGroup = $bindable(),
		dotColor,
		createHint,
		onSubmit,
		onChange
	}: Props = $props()

	let filterText = $state('')
	let listOpen = $state(false)
	let field: HTMLDivElement | undefined = $state()

	let groups = $derived(workspace ? ($labelCache[workspace]?.groups ?? []) : [])
	let newGroupTaken = $derived(isExistingGroupName(groups, newGroup))

	// An uncolored group gets a hollow ring, as in the Labels settings: a gray dot would read as
	// the pickable gray.
	function dotClass(color: LabelColor | undefined) {
		return color ? LABEL_COLOR_SWATCHES[color] : 'border border-gray-400'
	}

	function pick(value: string | undefined) {
		group = value
		onChange?.()
	}

	function startNew(typed: string) {
		newGroup = typed.trim()
		listOpen = false
		onChange?.()
	}

	function cancelNew() {
		newGroup = undefined
		onChange?.()
	}

	// The Select ignores clicks inside any `.dropdown-portal`, and the label picker puts this
	// field in one, so its list would stay open over the rest of the form. The list renders in
	// a portal of its own, which holds no part of the field: a click there is a pick.
	function closeList(e: PointerEvent) {
		const target = e.target as Element | null
		if (!listOpen || !target || !field || field.contains(target)) {
			return
		}
		const portal = target.closest('.dropdown-portal')
		if (portal && !portal.contains(field)) {
			return
		}
		listOpen = false
	}

	// Escape closes the open list and goes no further: left to bubble, it also closes the
	// dropdown or page holding this field.
	function onFieldKeydown(e: KeyboardEvent) {
		if (e.key === 'Escape' && listOpen) {
			e.preventDefault()
			e.stopPropagation()
			listOpen = false
		}
	}
</script>

<svelte:document onpointerdown={closeList} />

<div class="flex flex-col gap-1">
	{#if newGroup != undefined}
		<div class="flex flex-row items-center gap-1">
			<TextInput
				bind:value={newGroup}
				size="sm"
				class="grow"
				error={newGroupTaken}
				inputProps={{
					autofocus: true,
					placeholder: 'New group name',
					maxlength: 50,
					onkeydown: (e: KeyboardEvent) => {
						if (e.key === 'Enter') {
							e.preventDefault()
							onSubmit()
						}
					}
				}}
			/>
			<Button
				variant="subtle"
				unifiedSize="sm"
				startIcon={{ icon: X }}
				iconOnly
				aria-label="Pick an existing group instead"
				onClick={cancelNew}
			/>
		</div>
		{#if newGroupTaken}
			<span class="text-2xs text-red-600 dark:text-red-400">
				A group named {newGroup.trim()} already exists. Pick it from the list instead.
			</span>
		{:else}
			<span class="text-2xs text-hint">{createHint} An item takes one label of the group.</span>
		{/if}
	{:else}
		{#snippet pickedDot()}
			<span class="block w-2 h-2 rounded-full {dotClass(dotColor)}"></span>
		{/snippet}
		<div bind:this={field} {@attach keydownHere(onFieldKeydown)}>
			<Select
				items={groups.map((g) => ({ label: g.name, value: g.name }))}
				bind:value={() => group, pick}
				bind:filterText
				bind:open={listOpen}
				placeholder="No group"
				clearable
				size="sm"
				RightIcon={ChevronDown}
				noItemsMsg="No groups yet"
				onCreateItem={startNew}
				createText={`New group: ${filterText.trim()}`}
				itemButtonWrapperClasses="flex items-center gap-2"
				inputLeadingSnippet={group ? pickedDot : undefined}
				inputClass={group ? 'pl-6' : undefined}
			>
				{#snippet startSnippet({ item })}
					<!-- The create row keeps an empty slot, so its text lines up with the group names. -->
					<span
						class="block w-2 h-2 rounded-full shrink-0 {item.__is_create
							? ''
							: dotClass(groups.find((g) => g.name === item.value)?.color)}"
					></span>
				{/snippet}
				{#snippet bottomSnippet({ close })}
					<Button
						variant="subtle"
						unifiedSize="sm"
						startIcon={{ icon: Plus }}
						wrapperClasses="border-t border-border-light"
						btnClasses="w-full rounded-none font-medium"
						onClick={() => {
							const typed = filterText
							close()
							startNew(typed)
						}}
					>
						New group
					</Button>
				{/snippet}
			</Select>
		</div>
		{#if group}
			<span class="text-2xs text-hint">An item takes one label of the group.</span>
		{/if}
	{/if}
</div>
