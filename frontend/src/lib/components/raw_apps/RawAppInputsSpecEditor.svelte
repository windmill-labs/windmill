<script lang="ts">
	import type { Schema, SchemaProperty } from '$lib/common'
	import type { RunnableWithFields } from '../apps/inputType'
	import FieldHeader from '../FieldHeader.svelte'
	import InputTransformForm from '../InputTransformForm.svelte'
	import InputTransformPickers from '../InputTransformPickers.svelte'
	import { useWorkspaceStorageConfigured } from '../inputTransformEnv.svelte'
	import type ItemPicker from '../ItemPicker.svelte'
	import type VariableEditor from '../VariableEditor.svelte'
	import Tooltip from '../Tooltip.svelte'
	import ToggleButtonGroup from '../common/toggleButton-v2/ToggleButtonGroup.svelte'
	import ToggleButton from '../common/toggleButton-v2/ToggleButton.svelte'
	import { Shield, Lock } from 'lucide-svelte'
	import Toggle from '../Toggle.svelte'
	import Select from '$lib/components/select/Select.svelte'
	import { Alert } from '$lib/components/common'
	import {
		useOperatingUser,
		useOperatingWorkspace
	} from '$lib/components/operatingWorkspace.svelte'

	const operatingWorkspace = useOperatingWorkspace()
	const operatingUser = useOperatingUser()
	const actingUser = $derived(operatingUser.current)
	let opWs = $derived($operatingWorkspace)

	let ctxProperties = $derived([
		{
			value: 'username',
			label: 'Username',
			subtitle: `string — "${actingUser?.username ?? 'unknown'}"`
		},
		{ value: 'email', label: 'Email', subtitle: `string — "${actingUser?.email ?? 'unknown'}"` },
		{
			value: 'groups',
			label: 'Groups',
			subtitle: `string[] — ${JSON.stringify(actingUser?.groups ?? [])}`
		},
		{
			value: 'workspace',
			label: 'Workspace',
			subtitle: `string — "${opWs ?? 'unknown'}"`
		},
		{ value: 'author', label: 'Author', subtitle: `string — "${actingUser?.email ?? 'unknown'}"` }
	])

	type Field = NonNullable<RunnableWithFields['fields']>[string] & {
		fieldType?: string
		format?: string
		customTitle?: string
		tooltip?: string
		allowTypeChange?: boolean
	}

	interface Props {
		fields: Record<string, Field>
		schema?: Schema
		allowTypeChange?: boolean
		suggestContextFor?: string[]
	}

	let {
		fields = $bindable(),
		schema,
		allowTypeChange = true,
		suggestContextFor = []
	}: Props = $props()
	let pickForField = $state<string>()
	let itemPicker = $state<ItemPicker>()
	let variableEditor = $state<VariableEditor>()
	const s3Storage = useWorkspaceStorageConfigured(() => opWs)

	function propertyFor(key: string, field: Field): SchemaProperty {
		const property = schema?.properties?.[key]
		// Visibility is evaluated on actual arguments in Test. A viewer-supplied argument
		// is unknown here, and a false showExpr would erase a saved static value.
		if (property) {
			// ArgInput follows a changing default if it equals the old value. An explicit
			// static value must stay fixed even if it happens to match that default.
			return {
				...property,
				showExpr: undefined,
				default: field.type === 'static' && field.value !== undefined ? undefined : property.default
			}
		}
		return {
			type: field.fieldType === 'select' || field.fieldType === 'text' ? 'string' : field.fieldType,
			format: field.format,
			enum: 'selectOptions' in field ? field.selectOptions?.slice() : undefined
		}
	}

	let inputSchema = $derived.by(() => {
		const editable = $state({
			required: schema?.required,
			properties: Object.fromEntries(
				Object.entries(fields).map(([key, field]) => [key, propertyFor(key, field)])
			)
		})
		return editable
	})

	function changeSource(field: Field, type: Field['type']) {
		if (field.type === 'ctx' && type !== 'ctx') Reflect.deleteProperty(field, 'ctx')
		field.type = type
	}

	function staticValueError(value: unknown, choices: SchemaProperty['enum']) {
		if (value == null || !choices?.length) return
		if (typeof value === 'string' && /^\$(?:var|res|jsonvar):/.test(value)) return
		if (!choices.some((item) => (typeof item === 'object' ? item?.value : item) === value)) {
			return 'This fixed value is no longer available. Choose a new value.'
		}
	}
</script>

<div class="flex flex-col gap-6">
	{#each Object.entries(fields) as [key, field] (key)}
		{@const property = inputSchema.properties[key]}
		{#snippet header()}
			<div class="flex w-full min-w-0 flex-wrap items-center justify-between gap-2">
				<FieldHeader
					label={field.customTitle ?? key}
					type={property.type}
					format={property.format}
					contentEncoding={property.contentEncoding}
					required={schema?.required?.includes(key)}
					simpleTooltip={field.tooltip}
				/>
				{#if allowTypeChange && field.allowTypeChange !== false}
					<ToggleButtonGroup
						noWFull
						class="h-5"
						selected={field.type}
						onSelected={(type) => changeSource(field, type)}
					>
						{#snippet children({ item })}
							<ToggleButton
								{item}
								size="sm"
								class="h-full"
								value="user"
								label="Frontend"
								tooltip="Supplied by the app when it calls this function"
							/>
							<ToggleButton
								{item}
								size="sm"
								class="h-full"
								value="static"
								label="Static"
								tooltip="Use a fixed value"
							/>
							<ToggleButton
								{item}
								size="sm"
								class="h-full"
								value="ctx"
								label="Context"
								tooltip="Set by the server from the viewer’s context"
							/>
						{/snippet}
					</ToggleButtonGroup>
				{/if}
			</div>
		{/snippet}

		<div class="flex flex-col gap-1">
			{#if field.type === 'static'}
				<InputTransformForm
					{header}
					error={staticValueError(field.value, property.enum)}
					indentUnderHeader={false}
					bind:schema={inputSchema}
					argName={key}
					argExtra={property}
					bind:arg={fields[key]}
					previousModuleId={undefined}
					noConnect
					noDynamicToggle
					noJavascript
					workspace={opWs}
					{itemPicker}
					{variableEditor}
					bind:pickForField
					s3StorageConfigured={s3Storage.current}
				/>
			{:else}
				{@render header()}
				{#if property.description}
					<p class="text-xs text-secondary">{property.description}</p>
				{/if}
			{/if}
			{#if field.type === 'ctx'}
				<div class="w-full">
					<Select
						items={ctxProperties}
						bind:value={field.ctx}
						placeholder="Select context property"
					/>
					{#if field.ctx}
						<span class="text-2xs italic text-tertiary mt-1 flex items-center gap-1">
							<Shield size={12} />
							The backend supplies this value. Viewers can’t change it.
						</span>
					{/if}
				</div>
			{:else if field.type === 'user'}
				{#if suggestContextFor.includes(key)}
					<Alert type="warning" size="xs" title="A viewer can send any value">
						If this identifies the viewer, switch it to context so the server fills it.
					</Alert>
				{/if}
			{/if}
			{#if field.type === 'user' && ((property.type === 'object' && property.format?.startsWith('resource-') && property.format !== 'resource-s3_object') || field.fieldType === 'resource')}
				<div class="flex flex-row items-center">
					<Toggle
						size="xs"
						bind:checked={field.allowUserResources}
						options={{
							left: 'Fixed resources only',
							right: 'Allow user resources'
						}}
					/>
					<Tooltip
						>Enable only if this function can safely use resources supplied by the viewer.</Tooltip
					>
				</div>
			{/if}
			{#if field.type === 'user'}
				<div class="flex flex-row items-center gap-1">
					<Toggle
						size="xs"
						checked={Boolean(field.sensitive)}
						on:change={(e) => {
							if (e.detail) {
								field.sensitive = true
							} else {
								delete field.sensitive
							}
						}}
						textClass="!text-tertiary"
						options={{
							right: 'Sensitive'
						}}
					/>
					<Lock size={12} class="text-tertiary" />
					<Tooltip
						>The value is encrypted before being stored in the job's args, so it is not exposed in
						plaintext to anyone with read access to the job. The script still receives the decrypted
						value at runtime.</Tooltip
					>
				</div>
			{/if}
		</div>
	{/each}
</div>

<InputTransformPickers
	args={fields}
	{pickForField}
	workspace={opWs}
	bind:itemPicker
	bind:variableEditor
/>
