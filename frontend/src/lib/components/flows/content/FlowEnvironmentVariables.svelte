<script lang="ts">
	import CollapseLink from '$lib/components/CollapseLink.svelte'
	import { getContext, setContext } from 'svelte'
	import { watch } from 'runed'
	import type { PropPickerWrapperContext } from '../propPicker/PropPickerWrapper.svelte'
	import { writable } from 'svelte/store'
	import type { FlowEditorContext } from '../types'
	import { Button } from '$lib/components/common'
	import { DollarSign, Plus, Trash2 } from 'lucide-svelte'
	import FlowCard from '../common/FlowCard.svelte'
	import JsonEditor from '$lib/components/JsonEditor.svelte'
	import Label from '$lib/components/Label.svelte'
	import Select from '$lib/components/select/Select.svelte'
	import ItemPicker from '$lib/components/ItemPicker.svelte'
	import ResourcePicker from '$lib/components/ResourcePicker.svelte'
	import { VariableService } from '$lib/gen'
	import { useOperatingWorkspace } from '$lib/components/operatingWorkspace.svelte'

	const operatingWorkspace = useOperatingWorkspace()

	interface Props {
		noEditor: boolean
	}

	type EnvVarType = 'string' | 'json' | 'resource'

	interface EnvVarEntry {
		id: string
		key: string
		value: any
		type: EnvVarType
		displayValue: string
		error?: string
	}

	let { noEditor }: Props = $props()

	const { flowStore, opWorkspace } = getContext<FlowEditorContext>('FlowEditorContext')
	let opWs = $derived(opWorkspace?.() ?? $operatingWorkspace)

	if (!flowStore.val.value.flow_env) {
		flowStore.val.value.flow_env = {}
	}
	let flowEnvVarsMap = $derived(new Map(Object.entries(flowStore.val.value.flow_env || {})))

	function determineValueType(value: any): EnvVarType {
		if (typeof value === 'string') {
			if (value.startsWith('$res:')) {
				return 'resource'
			}
			try {
				JSON.parse(value)
				return value.trim().startsWith('{') ||
					value.trim().startsWith('[') ||
					value.trim().startsWith('"')
					? 'json'
					: 'string'
			} catch {
				return 'string'
			}
		}
		return 'json'
	}

	let flowEnvTypes = $state<Record<string, EnvVarType>>({})

	const typeOptions: { label: string; value: EnvVarType }[] = [
		{ label: 'String', value: 'string' },
		{ label: 'JSON', value: 'json' },
		{ label: 'Resource', value: 'resource' }
	]

	// Track resource paths separately for bind:value with ResourcePicker
	let resourcePaths = $state<Record<string, string | undefined>>({})

	// Initialize resourcePaths from existing flow_env values
	for (const [key, value] of Object.entries(flowStore.val.value.flow_env || {})) {
		if (typeof value === 'string' && value.startsWith('$res:')) {
			resourcePaths[key] = value.substring('$res:'.length)
		}
	}

	// Initialize types for new keys and sync resourcePaths → flow_env
	$effect(() => {
		for (const [key, value] of flowEnvVarsMap.entries()) {
			if (!flowEnvTypes[key]) {
				flowEnvTypes[key] = determineValueType(value)
			}
		}
		for (const [key, path] of Object.entries(resourcePaths)) {
			if (flowStore.val.value.flow_env && flowEnvTypes[key] === 'resource') {
				const newVal = '$res:' + (path || '')
				if (flowStore.val.value.flow_env[key] !== newVal) {
					flowStore.val.value.flow_env[key] = newVal
					flowStore.val = flowStore.val
				}
			}
		}
	})

	// Convert values when user changes the type dropdown
	let prevTypes: Record<string, EnvVarType> = {}
	$effect(() => {
		for (const [key, type] of Object.entries(flowEnvTypes)) {
			if (prevTypes[key] && prevTypes[key] !== type) {
				updateEnvType(key, type)
			}
			prevTypes[key] = type
		}
	})

	let flowEnvEntries = $derived(
		Array.from(flowEnvVarsMap.entries()).map(([key, value]): EnvVarEntry => {
			const stringValue = typeof value === 'string' ? value : JSON.stringify(value, null, 2)
			const type = flowEnvTypes[key] || determineValueType(value)
			return {
				id: key,
				key,
				value,
				type,
				displayValue: stringValue,
				error: undefined
			}
		})
	)

	function addEnvVar() {
		const existingKeys = Array.from(flowEnvVarsMap.keys())
		let counter = 1
		let newKey = `VAR_${counter}`
		while (existingKeys.includes(newKey)) {
			counter++
			newKey = `VAR_${counter}`
		}

		if (!flowStore.val.value.flow_env) {
			flowStore.val.value.flow_env = {}
		}
		flowStore.val.value.flow_env[newKey] = ''
		flowEnvTypes[newKey] = 'string'
		flowStore.val = flowStore.val
	}

	function removeEnvVar(key: string) {
		if (flowStore.val.value.flow_env && key in flowStore.val.value.flow_env) {
			delete flowStore.val.value.flow_env[key]
			delete flowEnvTypes[key]
			delete resourcePaths[key]
			flowStore.val = flowStore.val
		}
	}

	function updateEnvValue(key: string, value: string, type: EnvVarType) {
		if (flowStore.val.value.flow_env) {
			if (type === 'json') {
				try {
					const parsed = JSON.parse(value)
					flowStore.val.value.flow_env[key] = parsed
				} catch (e) {
					flowStore.val.value.flow_env[key] = value
				}
			} else {
				flowStore.val.value.flow_env[key] = value
			}
			flowStore.val = flowStore.val
		}
	}

	function updateEnvKey(oldKey: string, newKey: string) {
		if (flowStore.val.value.flow_env && oldKey !== newKey && newKey.trim() !== '') {
			const value = flowStore.val.value.flow_env[oldKey]
			const type = flowEnvTypes[oldKey] || 'string'

			const newEnvVars: Record<string, any> = {}
			for (const [k, v] of flowEnvVarsMap.entries()) {
				if (k === oldKey) {
					newEnvVars[newKey] = value
				} else {
					newEnvVars[k] = v
				}
			}

			flowStore.val.value.flow_env = newEnvVars
			delete flowEnvTypes[oldKey]
			flowEnvTypes[newKey] = type

			// Move resource path if applicable
			if (type === 'resource' && oldKey in resourcePaths) {
				resourcePaths[newKey] = resourcePaths[oldKey]
				delete resourcePaths[oldKey]
			}

			flowStore.val = flowStore.val
		}
	}

	function updateEnvType(key: string, newType: EnvVarType) {
		if (flowStore.val.value.flow_env && key in flowStore.val.value.flow_env) {
			flowEnvTypes[key] = newType

			if (newType === 'resource') {
				flowStore.val.value.flow_env[key] = '$res:'
				resourcePaths[key] = ''
			} else if (newType === 'json') {
				delete resourcePaths[key]
				const currentValue = flowStore.val.value.flow_env[key]
				if (typeof currentValue === 'string') {
					try {
						flowStore.val.value.flow_env[key] = JSON.parse(currentValue)
					} catch {
						// keep as string if not valid JSON
					}
				}
			} else {
				delete resourcePaths[key]
				const currentValue = flowStore.val.value.flow_env[key]
				if (typeof currentValue !== 'string') {
					flowStore.val.value.flow_env[key] = JSON.stringify(currentValue, null, 2)
				}
			}
			flowStore.val = flowStore.val
		}
	}

	function setVarPath(key: string, path: string) {
		if (flowStore.val.value.flow_env) {
			flowStore.val.value.flow_env[key] = '$var:' + path
			flowStore.val = flowStore.val
		}
	}

	let variablePicker: ItemPicker | undefined = $state(undefined)
	let pickForKey: string | undefined = $state(undefined)

	watch(
		() => opWs,
		() => variablePicker?.reloadItems()
	)

	setContext<PropPickerWrapperContext>('PropPickerWrapper', {
		inputMatches: writable(undefined),
		connectProp: () => {},
		propPickerConfig: writable(undefined),
		clearConnect: () => {},
		openPicker: () => {},
		pickerMode: () => 'pane' as const,
		setPickTarget: () => {},
		onPick: () => {},
		exprBeingEdited: writable([])
	})
</script>

<div class="min-h-full">
	<FlowCard {noEditor} title="Flow variables">
		<div class="flex flex-col gap-4 p-4 min-h-full flex-1">
			<div class="flex flex-col gap-1">
				<p class="text-xs text-secondary">Reusable values that any step of this flow can read.</p>
				<CollapseLink text="How to reference them" class="mb-0">
					<div class="text-2xs text-secondary flex flex-col gap-1 pt-1">
						<span>
							In a step input or JavaScript expression, use <code>flow_env.NAME</code> or
							<code>flow_env["NAME"]</code>. They also appear in the property picker.
						</span>
						<span>
							A string value can point to a workspace variable with the <DollarSign
								size={10}
								class="inline"
							/> button. A resource value is resolved at run time.
						</span>
					</div>
				</CollapseLink>
			</div>

			{#if flowEnvEntries.length === 0 && noEditor}
				<p class="text-xs text-hint">No flow variables.</p>
			{/if}

			{#each flowEnvEntries as entry (entry.id)}
				<div class="flex flex-col gap-2 p-3 border rounded-md bg-surface-tertiary">
					<div class="flex flex-wrap items-start gap-2">
						<Label label="Name" class="flex-1 min-w-32">
							<input
								type="text"
								value={entry.key}
								onblur={(e) => {
									const newKey = e.currentTarget.value.trim()
									if (newKey !== entry.key && newKey !== '') {
										updateEnvKey(entry.key, newKey)
									}
								}}
								disabled={noEditor}
								class="input w-full"
								placeholder="NAME"
							/>
						</Label>

						<Label label="Type" class="w-28">
							<Select
								bind:value={flowEnvTypes[entry.key]}
								items={typeOptions}
								disabled={noEditor}
								size="sm"
								class="text-sm"
							/>
						</Label>

						{#if !noEditor}
							<Button
								iconOnly
								variant="subtle"
								unifiedSize="md"
								startIcon={{ icon: Trash2 }}
								onClick={() => removeEnvVar(entry.key)}
								wrapperClasses="self-end"
								title="Remove {entry.key}"
								aria-label="Remove {entry.key}"
							/>
						{/if}
					</div>

					<Label label="Value">
						{#if entry.type === 'resource'}
							<ResourcePicker
								bind:value={resourcePaths[entry.key]}
								disabled={noEditor}
								workspace={opWs}
							/>
						{:else if entry.type === 'json'}
							<div class="w-full">
								<JsonEditor
									bind:code={entry.displayValue}
									disabled={noEditor}
									class="min-h-[60px] max-h-[200px]"
									on:change={() => {
										updateEnvValue(entry.key, entry.displayValue, 'json')
									}}
								/>
							</div>
						{:else}
							<div class="relative group w-full">
								<input
									type="text"
									value={entry.displayValue}
									oninput={(e) => updateEnvValue(entry.key, e.currentTarget.value, 'string')}
									disabled={noEditor}
									class="input w-full"
									placeholder="Value"
								/>
								{#if !noEditor}
									<Button
										iconOnly
										startIcon={{ icon: DollarSign }}
										unifiedSize="sm"
										onClick={() => {
											pickForKey = entry.key
											variablePicker?.openDrawer?.()
										}}
										wrapperClasses="opacity-0 group-hover:opacity-100 group-focus-within:opacity-100 transition-opacity absolute right-2 top-1/2 -translate-y-1/2 bg-surface-input"
										variant="subtle"
										title="Use a workspace variable"
									/>
								{/if}
							</div>
							{#if typeof entry.value === 'string' && entry.value.startsWith('$var:') && entry.value.length > 5}
								<div class="text-2xs text-secondary">
									Linked to workspace variable <a
										href="/variables#{entry.value.slice(5)}"
										target="_blank"
										class="text-accent underline font-normal">{entry.value.slice(5)}</a
									>
								</div>
							{/if}
						{/if}
					</Label>
				</div>
			{/each}

			{#if !noEditor}
				<div class="flex">
					<Button
						variant="default"
						unifiedSize="sm"
						startIcon={{ icon: Plus }}
						onClick={addEnvVar}
					>
						Add variable
					</Button>
				</div>
			{/if}
		</div>
	</FlowCard>
</div>

<ItemPicker
	bind:this={variablePicker}
	pickCallback={(path, _) => {
		if (pickForKey) {
			setVarPath(pickForKey, path)
			pickForKey = undefined
		}
	}}
	itemName="Variable"
	extraField="path"
	loadItems={async () =>
		(await VariableService.listVariable({ workspace: opWs ?? '' })).map((x) => ({
			name: x.path,
			...x
		}))}
/>
