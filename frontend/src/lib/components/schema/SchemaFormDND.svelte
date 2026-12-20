<script lang="ts">
	import { createEventDispatcher, tick, untrack } from 'svelte'
	import { dragHandle, SOURCES, TRIGGERS } from '@windmill-labs/svelte-dnd-action'
	import SchemaForm from '../SchemaForm.svelte'
	import { GripVertical } from 'lucide-svelte'
	import type { Schema } from '$lib/common'
	import { deepEqual } from 'fast-equals'
	import { fieldActionLabel, type SchemaDiff } from '$lib/components/schema/schemaUtils.svelte'
	import { generateRandomString, readFieldsRecursively, type DynamicInput } from '$lib/utils'
	interface Props {
		schema: Schema
		args?: Record<string, any>
		prettifyHeader?: boolean
		onlyMaskPassword?: boolean
		disablePortal?: boolean
		disabled?: boolean
		hiddenArgs?: string[]
		nestedParent?: { label: string; nestedParent: any | undefined } | undefined
		disableDnd?: boolean
		shouldDispatchChanges?: boolean
		diff?: Record<string, SchemaDiff>
		nestedClasses?: string
		isValid?: boolean
		noVariablePicker?: boolean
		helperScript?: DynamicInput.HelperScript
		className?: string
		dndType?: string
		lightHeaderFont?: boolean
		workspace?: string | undefined
		fillNullableDefault?: boolean
		fieldActions?: import('svelte').Snippet<[string]>
		compact?: boolean
		fieldsOnly?: boolean
		deferRequired?: boolean
		fieldEditor?: { name?: string; content: import('svelte').Snippet }
		shouldHideNoInputs?: boolean
	}

	let {
		schema = $bindable(),
		args = $bindable(undefined),
		prettifyHeader = false,
		onlyMaskPassword = false,
		disablePortal = false,
		disabled = false,
		hiddenArgs = [],
		nestedParent = undefined,
		disableDnd = false,
		shouldDispatchChanges = false,
		helperScript = undefined,
		diff = {},
		nestedClasses = '',
		isValid = $bindable(true),
		noVariablePicker = false,
		className = '',
		dndType = generateRandomString(),
		lightHeaderFont,
		workspace = undefined,
		fieldActions,
		compact,
		fieldsOnly,
		deferRequired,
		fieldEditor,
		shouldHideNoInputs,
		fillNullableDefault = true
	}: Props = $props()

	$effect.pre(() => {
		if (args == undefined) {
			args = {}
		}
	})
	const dispatch = createEventDispatcher()
	const flipDurationMs = 200

	let items = $state(computeItems())

	let dragDisabledState = $state(true)

	function computeItems() {
		return (
			($state.snapshot(schema?.order) ?? Object.keys(schema?.properties ?? {}) ?? []).map(
				(key) => ({
					id: key,
					value: key
				})
			) ?? []
		)
	}

	function updateItems() {
		const newItems = computeItems()
		if (!deepEqual(newItems, items)) {
			items = newItems
		}
	}

	let dragStartTime = 0
	const DRAG_GRACE_PERIOD_MS = 200

	function handleConsider(e) {
		const { items: newItems, info } = e.detail

		// Keyboard reordering finalizes each arrow move, then stops with a consider event.
		// Resume schema updates even if the user dropped the field without moving it.
		if (info.trigger === TRIGGERS.DRAG_STOPPED) {
			dragDisabledState = true
			return
		}
		dragDisabledState = false
		if (info.trigger === TRIGGERS.DRAG_STARTED) {
			dragStartTime = Date.now()
			items = $state.snapshot(newItems)
			return
		}

		// Ignore reorders during grace period so small movements don't cause jumps
		if (Date.now() - dragStartTime < DRAG_GRACE_PERIOD_MS) {
			return
		}

		items = $state.snapshot(newItems)
	}

	async function handleFinalize(e) {
		const { items: newItems, info } = e.detail
		const focused = info.source === SOURCES.KEYBOARD ? document.activeElement : null
		dragDisabledState = true
		items = $state.snapshot(newItems)
		const newOrder = items.map((item) => item.value)
		dispatch('reorder', newOrder)
		// Moving a keyed row up can blur it before the next arrow or drop key arrives.
		if (focused instanceof HTMLElement) {
			await tick()
			if (document.activeElement === document.body) focused.focus()
		}
	}
	$effect(() => {
		readFieldsRecursively(schema)
		dragDisabledState && untrack(() => updateItems())
	})
</script>

{#snippet fieldHeaderActions(name: string)}
	{@render fieldActions?.(name)}
	{#if !disableDnd}
		<div
			class="handle cursor-move text-tertiary {fieldsOnly ? 'p-1.5' : 'p-1'}"
			aria-label={`Reorder field ${fieldActionLabel(name, schema.properties?.[name]?.title)}`}
			title="Drag to reorder or press Space, move with the arrow keys and press Space again"
			use:dragHandle
		>
			<GripVertical size={16} />
		</div>
	{/if}
{/snippet}

<SchemaForm
	fieldHeaderActions={fieldActions && !disabled ? fieldHeaderActions : undefined}
	{nestedClasses}
	{compact}
	{fieldsOnly}
	{deferRequired}
	{shouldHideNoInputs}
	{fieldEditor}
	{hiddenArgs}
	on:click
	on:change
	on:reorder
	on:consider={handleConsider}
	on:finalize={handleFinalize}
	on:acceptChange
	on:rejectChange
	on:nestedChange
	bind:args
	{prettifyHeader}
	{onlyMaskPassword}
	{disablePortal}
	{disabled}
	{fillNullableDefault}
	{helperScript}
	{className}
	bind:schema
	dndConfig={disableDnd
		? undefined
		: {
				items,
				flipDurationMs,
				autoAriaDisabled: true,
				dropTargetStyle: {},
				type: dndType,
				morphDisabled: true
			}}
	{items}
	{diff}
	{nestedParent}
	{shouldDispatchChanges}
	bind:isValid
	{noVariablePicker}
	{lightHeaderFont}
	{workspace}
>
	{#snippet actions()}
		{#if !disableDnd && !fieldActions}
			<div class="w-4 h-6 cursor-move ml-2 handle mt-[9px]" aria-label="drag-handle" use:dragHandle>
				<GripVertical size={16} />
			</div>
		{/if}
	{/snippet}
</SchemaForm>
