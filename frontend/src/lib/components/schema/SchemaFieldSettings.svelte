<script lang="ts">
	import type { Snippet } from 'svelte'
	import Label from '../Label.svelte'
	import { ChevronDown } from 'lucide-svelte'
	import Select from '../select/Select.svelte'
	import PropertyEditor from './PropertyEditor.svelte'
	import FlowPropertyEditor from './FlowPropertyEditor.svelte'
	import ToggleButtonGroup from '../common/toggleButton-v2/ToggleButtonGroup.svelte'
	import ToggleButton from '../common/toggleButton-v2/ToggleButton.svelte'
	import type ItemPicker from '../ItemPicker.svelte'
	import type VariableEditor from '../VariableEditor.svelte'
	import { fieldType, propertyForType } from './inputField'

	interface Props {
		property: Record<string, any>
		name: string
		nameField?: Snippet
		isFlowInput?: boolean
		isAppInput?: boolean
		showSensitiveToggle?: boolean
		displayWebhookWarning?: boolean
		locked: boolean
		required: boolean
		dynamic: boolean
		onTypeChange?: (type: string) => void
		onRequiredChange: (required: boolean) => void
		onDrawerClose: () => void
		workspace?: string
		itemPicker?: ItemPicker
		variableEditor?: VariableEditor
	}

	let {
		property = $bindable(),
		name,
		nameField,
		isFlowInput,
		isAppInput,
		showSensitiveToggle,
		displayWebhookWarning,
		locked,
		required,
		dynamic,
		onTypeChange,
		onRequiredChange,
		onDrawerClose,
		workspace,
		itemPicker,
		variableEditor
	}: Props = $props()

	const DYNAMIC_OPTIONS = [
		['DynSelect', 'dynselect'],
		['DynMultiselect', 'dynmultiselect']
	]

	const typeOptions = [
		['String', 'string'],
		['Number', 'number'],
		['Integer', 'integer'],
		['Boolean', 'boolean'],
		['Resource', 'resource'],
		['Object', 'object'],
		['OneOf', 'oneOf'],
		['Array', 'array'],
		['S3', 'S3']
	]

	const options = $derived(dynamic ? [...typeOptions, ...DYNAMIC_OPTIONS] : typeOptions)
	let advanced = $state(false)
	let typeOpen = $state(false)
	function changeType(value: string) {
		if (!value || locked || value === fieldType(property)) return
		property = {
			...propertyForType(value, name),
			description: property.description,
			title: property.title,
			placeholder: property.placeholder
		}
		onTypeChange?.(value)
	}
</script>

<PropertyEditor
	minW={!nameField}
	progressive={!!nameField}
	advanced={!nameField || advanced}
	bind:description={property.description}
	type={property?.type}
	bind:oneOf={property.oneOf}
	bind:pattern={property.pattern}
	bind:enum_={property.enum}
	bind:format={property.format}
	bind:contentEncoding={property.contentEncoding}
	bind:customErrorMessage={property.customErrorMessage}
	bind:nonEmpty={property.nonEmpty}
	bind:itemsType={property.items}
	bind:extra={property}
	bind:title={property.title}
	bind:placeholder={property.placeholder}
	bind:properties={property.properties}
	bind:order={property.order}
	{isFlowInput}
	{isAppInput}
	{showSensitiveToggle}
	{workspace}
>
	{#snippet typeeditor()}
		{#if nameField}
			<div
				class="grid grid-cols-[minmax(0,1.3fr)_minmax(0,1fr)] items-start gap-3"
				onkeydowncapture={(event) => {
					if (event.key === 'Escape' && typeOpen) {
						event.preventDefault()
						event.stopPropagation()
						typeOpen = false
					}
				}}
			>
				{@render nameField()}
				<Label label="Type">
					<Select
						RightIcon={ChevronDown}
						bind:open={typeOpen}
						items={options.map(([label, value]) => ({ label, value }))}
						disabled={locked}
						clearable={false}
						bind:value={() => fieldType(property), (v) => changeType(v)}
					/>
				</Label>
			</div>
		{:else if isFlowInput || isAppInput}
			<Label label="Type">
				<ToggleButtonGroup
					tabListClass="flex-wrap"
					class="h-auto"
					disabled={locked}
					bind:selected={() => fieldType(property), (v) => changeType(v)}
				>
					{#snippet children({ item })}
						{#each options as x (x[1])}
							<ToggleButton value={x[1]} label={x[0]} {item} />
						{/each}
					{/snippet}
				</ToggleButtonGroup>
			</Label>
		{/if}
	{/snippet}

	{#if isFlowInput || isAppInput}
		<FlowPropertyEditor
			onToggleAdvanced={nameField ? () => (advanced = !advanced) : undefined}
			advanced={!nameField || advanced}
			{workspace}
			{onDrawerClose}
			bind:defaultValue={property.default}
			{variableEditor}
			{itemPicker}
			bind:nullable={property.nullable}
			bind:disabled={property.disabled}
			type={property?.type}
			bind:oneOf={property.oneOf}
			bind:format={property.format}
			contentEncoding={property.contentEncoding}
			{required}
			pattern={property.pattern}
			password={property.password}
			propsNames={property.propsNames}
			bind:showExpr={property.showExpr}
			extra={property}
			customErrorMessage={property.customErrorMessage}
			itemsType={property.items}
			bind:properties={property.properties}
			bind:order={property.order}
			bind:requiredProperty={property.required}
			bind:hideCatalogPicker={property.hideCatalogPicker}
			bind:hideRawInput={property.hideRawInput}
			{displayWebhookWarning}
			on:requiredChange={(event) => onRequiredChange(event.detail.required)}
		/>
	{/if}
</PropertyEditor>
