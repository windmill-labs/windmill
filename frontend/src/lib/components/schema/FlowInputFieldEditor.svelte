<script lang="ts">
	import { onMount, untrack } from 'svelte'
	import type { Schema, SchemaProperty } from '$lib/common'
	import { Button } from '../common'
	import Label from '../Label.svelte'
	import TextInput from '../text_input/TextInput.svelte'
	import SchemaFieldSettings from './SchemaFieldSettings.svelte'
	import type ItemPicker from '../ItemPicker.svelte'
	import type VariableEditor from '../VariableEditor.svelte'
	import { fieldType, propertyForType } from './inputField'

	interface Props {
		schema: Schema
		original?: string
		locked: boolean
		dynamic: boolean
		displayWebhookWarning: boolean
		workspace?: string
		itemPicker?: ItemPicker
		variableEditor?: VariableEditor
		onDrawerClose: () => void
		onSave: (name: string, property: SchemaProperty, required: boolean) => void
		onCancel: () => void
	}

	let {
		schema,
		original,
		locked,
		dynamic,
		displayWebhookWarning,
		workspace,
		itemPicker,
		variableEditor,
		onDrawerClose,
		onSave,
		onCancel
	}: Props = $props()
	let name = $state(untrack(() => original ?? ''))
	let property = $state<SchemaProperty>(
		untrack(() =>
			original === undefined ? { type: 'string' } : $state.snapshot(schema.properties[original])
		)
	)
	let required = $state(
		untrack(() => original !== undefined && !!schema.required?.includes(original))
	)
	let input: TextInput
	let panel: HTMLDivElement
	const key = $derived(name.trim())
	const duplicate = $derived(key !== original && Object.hasOwn(schema.properties ?? {}, key))

	onMount(() => {
		const frame = requestAnimationFrame(() => panel.scrollIntoView({ block: 'nearest' }))
		if (!locked) input.focus()
		return () => cancelAnimationFrame(frame)
	})

	function save() {
		if (!key || duplicate) return
		const type = fieldType(property)
		if (
			(type === 'dynselect' || type === 'dynmultiselect') &&
			(original === undefined || fieldType(schema.properties[original]) !== type)
		) {
			property.format = propertyForType(type, key).format
		}
		onSave(key, $state.snapshot(property), required)
	}

	function onKeydown(event: KeyboardEvent) {
		if (event.defaultPrevented) return
		if (event.key === 'Escape') {
			event.preventDefault()
			event.stopPropagation()
			onCancel()
		} else if (
			event.key === 'Enter' &&
			(event.metaKey ||
				event.ctrlKey ||
				(event.target instanceof HTMLInputElement && event.target.hasAttribute('data-field-name')))
		) {
			event.preventDefault()
			event.stopPropagation()
			save()
		}
	}
</script>

<div
	class="mx-2 mt-1.5 mb-4 flex flex-col gap-4 rounded-lg border bg-surface-tertiary p-4 shadow-lg"
	bind:this={panel}
	role="region"
	aria-label={original === undefined ? 'Add field' : 'Edit field ' + original}
	data-input-field-editor
	{@attach (node) => {
		node.addEventListener('keydown', onKeydown)
		return () => node.removeEventListener('keydown', onKeydown)
	}}
>
	<SchemaFieldSettings
		bind:property
		{required}
		name={key}
		{locked}
		isFlowInput
		showSensitiveToggle
		{displayWebhookWarning}
		{workspace}
		{variableEditor}
		{itemPicker}
		{dynamic}
		{onDrawerClose}
		onTypeChange={(type) => {
			if (type === 'boolean') required = false
		}}
		onRequiredChange={(v) => (required = v)}
	>
		{#snippet nameField()}
			<Label label="Name">
				<TextInput
					bind:this={input}
					bind:value={name}
					error={duplicate ? 'This name is already in use' : undefined}
					inputProps={{
						placeholder: 'Field name',
						disabled: locked,
						'aria-label': 'Field name',
						'data-field-name': true
					}}
				/>
				{#if duplicate}
					<span class="text-xs text-red-600" role="alert">This name is already in use.</span>
				{/if}
			</Label>
		{/snippet}
	</SchemaFieldSettings>

	<div class="flex items-center justify-end gap-2">
		<Button unifiedSize="sm" variant="default" onClick={onCancel}>Cancel</Button>
		<Button unifiedSize="sm" variant="accent" disabled={!key || duplicate} onClick={save}>
			{original === undefined ? 'Add field' : 'Save'}
		</Button>
	</div>
</div>
