<script lang="ts">
	import { createBubbler } from 'svelte/legacy'

	const bubble = createBubbler()
	import type { Schema } from '$lib/common'
	import { type DynamicInput } from '$lib/utils'
	import { computeShow, quickjsSettled } from '$lib/utils/quickjsEval.svelte'
	import { Button } from './common'
	import type ItemPicker from './ItemPicker.svelte'
	import type VariableEditor from './VariableEditor.svelte'
	import VariablePicker from './VariablePicker.svelte'
	import ToggleButtonGroup from './common/toggleButton-v2/ToggleButtonGroup.svelte'
	import ToggleButton from './common/toggleButton-v2/ToggleButton.svelte'
	import { getResourceTypes } from './resourceTypesStore'
	import ArgInput from './ArgInput.svelte'
	import DynamicSelectApprovalPrompt from './DynamicSelectApprovalPrompt.svelte'
	import { createEventDispatcher, untrack } from 'svelte'
	import { deepEqual } from 'fast-equals'
	import {
		dragHandleZone,
		SHADOW_ITEM_MARKER_PROPERTY_NAME,
		type Options as DndOptions
	} from '@windmill-labs/svelte-dnd-action'
	import type { SchemaDiff } from '$lib/components/schema/schemaUtils.svelte'
	import type { ComponentCustomCSS } from './apps/types'
	import ResizeTransitionWrapper from './common/ResizeTransitionWrapper.svelte'
	import { twMerge } from 'tailwind-merge'
	import { useOperatingWorkspace } from '$lib/components/operatingWorkspace.svelte'

	const operatingWorkspace = useOperatingWorkspace()

	interface Props {
		schema: Schema | any
		hiddenArgs?: string[]
		/** Lists `deprecated` fields after the others, without touching the schema's own order. */
		deprecatedLast?: boolean
		schemaFieldTooltip?: Record<string, string>
		/** Per-field warning, shown on hover of a warning icon next to the field name. */
		schemaFieldWarnings?: Record<string, string>
		args?: Record<string, any>
		/** A map also explains why each argument is read-only beside its label. */
		disabledArgs?: string[] | ReadonlyMap<string, string>
		/** Delay required messages until blur. Set to false on submit to reveal them all. */
		deferRequiredErrors?: boolean
		disabled?: boolean
		isValid?: boolean
		autofocus?: boolean
		defaultValues?: Record<string, any>
		shouldHideNoInputs?: boolean
		compact?: boolean
		linkedSecrets?: string[]
		linkedSecretCandidates?: string[] | undefined
		noVariablePicker?: boolean
		flexWrap?: boolean
		noDelete?: boolean
		prettifyHeader?: boolean
		disablePortal?: boolean
		showSchemaExplorer?: boolean
		showReset?: boolean
		onlyMaskPassword?: boolean
		dndConfig?: DndOptions | undefined
		items?: { id: string; value: string }[] | undefined
		helperScript?: DynamicInput.HelperScript
		lightHeader?: boolean
		diff?: Record<string, SchemaDiff>
		nestedParent?: { label: string; nestedParent: any | undefined } | undefined
		shouldDispatchChanges?: boolean
		nestedClasses?: string
		dynamicEnums?: Record<string, any>
		largeGap?: boolean
		css?: ComponentCustomCSS<'schemaformcomponent'> | undefined
		displayType?: boolean
		appPath?: string | undefined
		className?: string
		lightHeaderFont?: boolean
		computeS3ForceViewerPolicies?:
			| (() =>
					| {
							allowed_resources: string[]
							allow_user_resources: boolean
							allow_workspace_resource: boolean
							file_key_regex: string
					  }
					| undefined)
			| undefined
		workspace?: string | undefined
		chatInputEnabled?: boolean
		/** See ArgInput's `fillNullableDefault`; nested forms inherit their parent input's value. */
		fillNullableDefault?: boolean
		actions?: import('svelte').Snippet<[{ item: { id: string; value: string } }]> | undefined
	}

	let {
		schema = $bindable(),
		hiddenArgs = [],
		deprecatedLast = false,
		schemaFieldTooltip = {},
		schemaFieldWarnings = {},
		args = $bindable(undefined),
		disabledArgs = [],
		deferRequiredErrors = false,
		disabled = false,
		isValid = $bindable(true),
		autofocus = false,
		defaultValues = {},
		shouldHideNoInputs = false,
		compact = false,
		linkedSecrets = $bindable([]),
		linkedSecretCandidates = undefined,
		noVariablePicker = false,
		flexWrap = false,
		noDelete = false,
		prettifyHeader = false,
		disablePortal = false,
		showSchemaExplorer = false,
		showReset = false,
		onlyMaskPassword = false,
		dndConfig = undefined,
		items = undefined,
		helperScript = undefined,
		lightHeader = false,
		diff = {},
		nestedParent = undefined,
		shouldDispatchChanges = false,
		nestedClasses = '',
		dynamicEnums = {},
		largeGap = false,
		css = undefined,
		displayType = true,
		appPath = undefined,
		className = '',
		lightHeaderFont = false,
		computeS3ForceViewerPolicies = undefined,
		workspace = undefined,
		chatInputEnabled = false,
		fillNullableDefault = true,
		actions: actions_render = undefined
	}: Props = $props()

	let ws = $derived(workspace ?? $operatingWorkspace)

	const dispatch = createEventDispatcher()

	let inputCheck: { [id: string]: boolean } = $state({})

	export function setDefaults() {
		const nargs = structuredClone($state.snapshot(defaultValues))

		Object.keys(schema?.properties ?? {}).forEach((key) => {
			if (schema?.properties[key].default != undefined && args && args[key] == undefined) {
				let value = schema?.properties[key].default
				nargs[key] = value === 'object' ? structuredClone($state.snapshot(value)) : value
			}
		})
		args = nargs
	}

	let keys: string[] = $state([])

	function removeExtraKey() {
		const nargs = {}
		Object.keys(args ?? {}).forEach((key) => {
			if (keys.includes(key) && args) {
				nargs[key] = args[key]
			}
		})
		args = nargs
	}

	let pickForField: string | undefined = $state()
	let itemPicker: ItemPicker | undefined = $state(undefined)
	let variableEditor: VariableEditor | undefined = $state(undefined)

	let resourceTypes: string[] | undefined = $state(undefined)

	async function loadResourceTypes() {
		resourceTypes = await getResourceTypes()
	}

	loadResourceTypes()

	function hasExtraKeys() {
		return Object.keys(args ?? {}).some((x) => !keys.includes(x))
	}

	function reorder() {
		let lkeys = Object.keys(schema?.properties ?? {})
		if (!deepEqual(schema?.order, lkeys) || !deepEqual(keys, lkeys)) {
			if (schema?.order && Array.isArray(schema.order)) {
				const n = {}
				;(schema.order as string[]).forEach((x) => {
					if (schema.properties && schema.properties[x] != undefined) {
						n[x] = schema.properties[x]
					}
				})
				Object.keys(schema.properties ?? {})
					.filter((x) => !schema.order?.includes(x))
					.forEach((x) => {
						n[x] = schema.properties[x]
					})
				if (
					!deepEqual(schema.properties, n) ||
					!deepEqual(Object.keys(schema.properties), Object.keys(n))
				) {
					schema.properties = n
				}
			}
			let nkeys = Object.keys(schema.properties ?? {})

			if (!deepEqual(keys, nkeys)) {
				keys = nkeys
				dispatch('change')
			}
		}
		// let missingKeys = keys.filter((x) => args && !(x in args))
		// console.log('missingKeys', missingKeys)
		// missingKeys.forEach((x) => {
		// 	if (args) {
		// 		args[x] = undefined
		// 	}
		// })

		if (!noDelete && hasExtraKeys()) {
			removeExtraKey()
		}
	}

	let hidden: Record<string, boolean> = $state({})
	const isDeprecated = (k: string) => schema?.properties?.[k]?.deprecated === true
	let orderedKeys = $derived(
		deprecatedLast
			? [...keys].sort((a, b) => Number(isDeprecated(a)) - Number(isDeprecated(b)))
			: keys
	)
	let fields = $derived(items ?? orderedKeys.map((x) => ({ id: x, value: x })))

	function handleHiddenFields(schema: Schema | any, args: Record<string, any>) {
		for (const x of fields) {
			const prop = schema?.properties?.[x.value]
			if (prop?.hideWhenChatEnabled && chatInputEnabled) {
				if (!hidden[x.value]) {
					hidden[x.value] = true
					delete args[x.value]
					inputCheck[x.value] = true
				}
				continue
			}
			if (prop?.showExpr) {
				const show = computeShow(prop.showExpr, args)
				if (show === undefined) continue
				if (show) {
					hidden[x.value] = false
				} else if (!hidden[x.value]) {
					hidden[x.value] = true
					// remove arg (important: will not trigger a re-render)
					delete args[x.value]
					// make sure it's made valid
					inputCheck[x.value] = true
				}
			}
		}
	}

	$effect.pre(() => {
		if (args == undefined || typeof args !== 'object') {
			args = {}
		}
	})

	$effect.pre(() => {
		schema?.order
		Object.keys(schema?.properties ?? {})
		schema && (untrack(() => reorder()), (hidden = {}))
	})
	$effect.pre(() => {
		;[schema, args]

		if (args && typeof args == 'object') {
			let hasShowExpr = false
			let hasHideWhenChatEnabled = false
			for (const key of fields) {
				const prop = schema?.properties?.[key.value]
				if (prop?.showExpr) {
					hasShowExpr = true
				}
				if (prop?.hideWhenChatEnabled && chatInputEnabled) {
					hasHideWhenChatEnabled = true
				}
			}
			if (!hasShowExpr && !hasHideWhenChatEnabled) {
				return
			}
			for (const key in args) {
				args[key]
			}
			quickjsSettled()
		}
		untrack(() => handleHiddenFields(schema, args ?? {}))
	})
	$effect.pre(() => {
		// A field that left the schema keeps its last check here; it must not block validity.
		isValid = keys.every((k) => !(k in inputCheck) || !!inputCheck[k])
	})

	let dynamicSelects = $derived(
		Object.values(schema?.properties ?? {}).map((p: any) =>
			/^dyn(multi)?select-/.test(p?.format ?? '')
		)
	)
	let hasDynamicSelect = $derived(dynamicSelects.some(Boolean))
</script>

{#if helperScript && hasDynamicSelect && !nestedParent}
	<DynamicSelectApprovalPrompt
		{helperScript}
		{workspace}
		banner
		allOptions={dynamicSelects.every(Boolean)}
	/>
{/if}
{#if showReset}
	<div class="flex flex-row-reverse w-full">
		<Button size="xs" color="light" on:click={() => setDefaults()}>
			Reset args to runnable's defaults
		</Button>
	</div>
{/if}
<!-- {JSON.stringify(schema.order)} -->
<!-- {JSON.stringify(schema)} -->
<div
	class="w-full {className} {flexWrap ? 'flex flex-row flex-wrap gap-x-6 ' : ''} {nestedClasses}"
	use:dragHandleZone={dndConfig ?? {
		items: [],
		dragDisabled: true,
		// A drag-disabled zone otherwise sets aria-disabled="true" on itself, which screen readers
		// and Playwright apply to every field inside it.
		autoAriaDisabled: true,
		zoneTabIndex: -1
	}}
	onfinalize={bubble('finalize')}
	onconsider={bubble('consider')}
>
	{#if keys.length > 0 && args}
		{#each fields as item, i (item.id)}
			{@const argName = item.value}
			{@const prop = schema?.properties?.[argName]}
			{@const argDisabled =
				disabled ||
				(Array.isArray(disabledArgs) ? disabledArgs.includes(argName) : disabledArgs.has(argName))}
			<ResizeTransitionWrapper
				vertical
				class={twMerge(
					typeof diff[argName] === 'object' &&
						diff[argName].diff !== 'same' &&
						'bg-red-300 dark:bg-red-800 rounded-md',
					item[SHADOW_ITEM_MARKER_PROPERTY_NAME] &&
						'!visible border-2 border-dashed border-blue-300 dark:border-blue-600 bg-blue-50 dark:bg-blue-900/20 rounded-md [&>*]:invisible'
				)}
				innerClass="w-full"
			>
				<!-- svelte-ignore a11y_click_events_have_key_events -->
				{#if !hiddenArgs.includes(argName) && keys.includes(argName)}
					{#if typeof diff[argName] === 'object' && diff[argName].oldSchema}
						{@const formerProperty = diff[argName].oldSchema}
						<div class="px-2">
							<ArgInput
								{lightHeaderFont}
								{disablePortal}
								{resourceTypes}
								{prettifyHeader}
								autofocus={i == 0 && autofocus ? true : null}
								label={argName}
								description={formerProperty?.description}
								value={args[argName]}
								type={formerProperty?.type}
								oneOf={formerProperty?.oneOf}
								required={formerProperty?.required}
								pattern={formerProperty?.pattern}
								valid={inputCheck[argName]}
								defaultValue={defaultValues?.[argName] ??
									structuredClone($state.snapshot(formerProperty?.default))}
								enum_={dynamicEnums?.[argName] ?? formerProperty?.enum}
								format={formerProperty?.format}
								contentEncoding={formerProperty?.contentEncoding}
								customErrorMessage={formerProperty?.customErrorMessage}
								properties={formerProperty?.properties}
								order={formerProperty?.order}
								nestedRequired={formerProperty?.required}
								itemsType={formerProperty?.items}
								disabled={argDisabled || formerProperty?.disabled}
								{compact}
								{variableEditor}
								{itemPicker}
								{pickForField}
								password={linkedSecrets.includes(argName)}
								extra={formerProperty}
								{showSchemaExplorer}
								simpleTooltip={schemaFieldTooltip[argName]}
								{onlyMaskPassword}
								nullable={formerProperty?.nullable}
								{fillNullableDefault}
								title={formerProperty?.title}
								placeholder={formerProperty?.placeholder}
								orderEditable={dndConfig != undefined}
								otherArgs={{ ...args, [argName]: undefined }}
								{helperScript}
								{lightHeader}
								hideNested={typeof diff[argName].diff === 'object'}
								diffStatus={undefined}
								{appPath}
								{computeS3ForceViewerPolicies}
								{workspace}
								{css}
								{displayType}
							/>
						</div>
					{/if}
					<!-- the padded row must stay inside this condition: rendering it for a hidden
					     field leaves its padding behind as a gap ResizeTransitionWrapper measures -->
					{#if args && typeof args == 'object' && prop && !hidden[argName]}
						<!-- svelte-ignore a11y_no_static_element_interactions -->
						<div
							class="flex flex-row items-center {largeGap ? 'pb-4' : 'pb-2'} "
							onclick={() => {
								dispatch('click', argName)
							}}
						>
							<ArgInput
								{lightHeaderFont}
								on:change={() => {
									dispatch('change')
								}}
								on:nestedChange={() => {
									dispatch('nestedChange')
								}}
								on:acceptChange={(e) => dispatch('acceptChange', e.detail)}
								on:rejectChange={(e) => dispatch('rejectChange', e.detail)}
								on:keydownCmdEnter={() => dispatch('keydownCmdEnter')}
								{disablePortal}
								{resourceTypes}
								{prettifyHeader}
								autofocus={i == 0 && autofocus ? true : null}
								label={argName}
								description={prop?.description}
								bind:value={args[argName]}
								type={prop?.type}
								oneOf={prop?.oneOf}
								required={schema?.required?.includes(argName)}
								pattern={prop?.pattern}
								bind:valid={inputCheck[argName]}
								defaultValue={defaultValues?.[argName] ??
									structuredClone($state.snapshot(prop?.default))}
								enum_={dynamicEnums?.[argName] ?? prop?.enum}
								format={prop?.format}
								contentEncoding={prop?.contentEncoding}
								customErrorMessage={prop?.customErrorMessage}
								bind:properties={
									() => prop?.properties,
									(v) => {
										if (prop) prop.properties = v
									}
								}
								bind:order={
									() => prop?.order,
									(v) => {
										if (prop) prop.order = v
									}
								}
								nestedRequired={prop?.required}
								itemsType={prop?.items}
								disabled={argDisabled || prop?.disabled}
								{deferRequiredErrors}
								{compact}
								{variableEditor}
								{itemPicker}
								bind:pickForField
								password={linkedSecrets.includes(argName)}
								extra={prop}
								{showSchemaExplorer}
								simpleTooltip={schemaFieldWarnings[argName] ?? schemaFieldTooltip[argName]}
								simpleTooltipWarning={argName in schemaFieldWarnings}
								{onlyMaskPassword}
								nullable={prop?.nullable}
								{fillNullableDefault}
								title={prop?.title}
								placeholder={prop?.placeholder}
								orderEditable={dndConfig != undefined}
								otherArgs={{ ...args, [argName]: undefined }}
								{helperScript}
								{lightHeader}
								diffStatus={diff[argName] ?? undefined}
								{nestedParent}
								{shouldDispatchChanges}
								{nestedClasses}
								{appPath}
								{computeS3ForceViewerPolicies}
								{workspace}
								{css}
								{displayType}
							>
								{#snippet fieldHeaderActions()}
									{#if !Array.isArray(disabledArgs) && disabledArgs.has(argName)}
										<span class="text-2xs text-secondary">{disabledArgs.get(argName)}</span>
									{/if}
								{/snippet}
								{#snippet actions()}
									{@render actions_render?.({ item })}
									{#if linkedSecretCandidates?.includes(argName)}
										<div class="relative">
											<ToggleButtonGroup
												selected={linkedSecrets.includes(argName) ? 'secret' : 'inlined'}
												on:selected={(e) => {
													if (e.detail === 'secret') {
														if (!linkedSecrets.includes(argName)) {
															linkedSecrets = [...linkedSecrets, argName]
														}
													} else {
														linkedSecrets = linkedSecrets.filter((s) => s !== argName)
													}
												}}
											>
												{#snippet children({ item })}
													<ToggleButton
														value="inlined"
														label="Inlined"
														tooltip="The value is inlined in the resource and thus has no special treatment."
														{item}
													/>
													<ToggleButton
														value="secret"
														label="Secret"
														tooltip="The value will be stored in a newly created linked secret variable at the same path. That variable can be permissioned differently, will be treated as a secret the UI, operators will not be able to load it and every access will generate a corresponding audit log."
														{item}
													/>
												{/snippet}
											</ToggleButtonGroup>
										</div>{/if}
								{/snippet}
							</ArgInput>
						</div>
					{/if}
				{/if}
			</ResizeTransitionWrapper>
		{/each}
	{:else if !shouldHideNoInputs}
		<div class="text-secondary text-xs">No inputs</div>
	{/if}
</div>
{#if !noVariablePicker}
	<VariablePicker
		bind:itemPicker
		bind:variableEditor
		workspace={ws}
		onPick={(path) => {
			if (pickForField && args) {
				args[pickForField] = '$var:' + path
			}
		}}
	/>
{/if}
