<script lang="ts">
	import { getContext, untrack } from 'svelte'
	import { ArrowRight, ChevronDown, ChevronRight } from 'lucide-svelte'
	import { Button } from '$lib/components/common'
	import Checkbox from '$lib/components/common/checkbox/Checkbox.svelte'
	import Modal from '$lib/components/common/modal/Modal.svelte'
	import ToggleButtonGroup from '$lib/components/common/toggleButton-v2/ToggleButtonGroup.svelte'
	import ToggleButton from '$lib/components/common/toggleButton-v2/ToggleButton.svelte'
	import HistoricInputs from '$lib/components/HistoricInputs.svelte'
	import FlowRunHistory from '../testing/FlowRunHistory.svelte'
	import SavedInputsPicker from '$lib/components/SavedInputsPicker.svelte'
	import JsonInputs from '$lib/components/JsonInputs.svelte'
	import CaptureTable from '$lib/components/triggers/CaptureTable.svelte'
	import CaptureIcon from '$lib/components/triggers/CaptureIcon.svelte'
	import type { TriggerContext } from '$lib/components/triggers'
	import { listenForEvent } from '../testing/flowTriggers'
	import FirstStepInputs from '$lib/components/FirstStepInputs.svelte'
	import { flushAllPendingEditorChanges } from '$lib/components/pendingEditorFlush'
	import { dropUndeclaredArgs, isWindmillTooBigObject } from '$lib/components/job_args'
	import { safeInputs, inputFields } from '$lib/components/runs/inputFields'
	import { shortValue } from '../testing/runLabel'
	import { isObject, isObjectTooBig } from '$lib/utils'
	import { getFlowTestSession, withoutInternalArgs } from '../testing/flowTestSession.svelte'
	import type { FlowEditorContext, FlowInputSourceRequest } from '../types'
	import {
		fieldsFromExample,
		importFields,
		matchingValues,
		newFieldTestValues,
		testValuesJson
	} from './flowInputSource'

	interface Props {
		request: FlowInputSourceRequest
		disabled: boolean
		workspace?: string
		isValid: boolean
		onClose: () => void
	}

	let { request, disabled, workspace, isValid, onClose }: Props = $props()
	const {
		flowStore,
		previewArgs,
		pathStore,
		initialPathStore,
		fakeInitialPath,
		selectionManager,
		customUi,
		detailPage
	} = getContext<FlowEditorContext>('FlowEditorContext')
	const triggers = getContext<TriggerContext | undefined>('TriggerContext')
	const session = getFlowTestSession()
	const sourcePath = $derived(session?.history.origin ?? $initialPathStore)
	const schema = $derived(flowStore.val.schema ?? {})
	let action = $derived(
		disabled && (request.action === 'import' || request.action === 'schema')
			? 'fill'
			: request.action
	)
	const editor = $derived(
		action === 'values' ? testValuesJson(schema, previewArgs.val ?? {}) : undefined
	)
	const capture = $derived('payloadData' in request ? request.payloadData : undefined)
	// The flow's page fills the inputs of a real run, not of a test.
	const title = $derived(
		{
			fill: detailPage ? 'Fill inputs' : 'Fill test inputs',
			import: 'Import fields',
			values: detailPage ? 'Edit inputs as JSON' : 'Edit test values as JSON',
			schema: 'Edit schema JSON'
		}[action]
	)
	const description = $derived(
		{
			fill: detailPage
				? 'Copy matching values into the form. Other values stay the same.'
				: 'Copy matching values into the test form. Other values stay the same.',
			import: 'Only new fields are selected by default. Existing test values stay the same.',
			values: detailPage
				? 'Replace the current values. Omitted fields return to their defaults.'
				: 'Replace the current test values. Omitted fields return to their defaults.',
			schema: 'Edit the field definitions for this flow.'
		}[action]
	)
	// Trigger events are captured from the editor, to test with: the flow's page has none to list.
	const sources = $derived([
		{ value: 'runs', label: 'Past runs' },
		{ value: 'saved', label: 'Saved inputs' },
		...(detailPage ? [] : [{ value: 'capture', label: 'Trigger events' }]),
		{ value: 'json', label: 'JSON' },
		...(action === 'import' ? [{ value: 'step', label: 'First step' }] : [])
	])
	let source = $state(
		untrack(() =>
			capture ? 'capture' : action === 'import' || !$initialPathStore ? 'json' : 'runs'
		)
	)
	let payload = $state.raw<unknown>(untrack(() => capture))
	let connectFirstNode = $state<() => void>()
	let selection = $state<Record<string, boolean>>({})
	let fillNewFields = $state(false)
	let reviewing = $state(false)
	let editingSaved = $state(false)

	function select(from: string, value: unknown) {
		// Pickers can finish a request or clear their selection after switching tabs.
		if (from !== source) return
		payload = value
		selection = {}
		fillNewFields = false
		reviewing = false
	}

	function prepare(input: unknown) {
		if (input == null) return
		if (!isObject(input)) return { error: 'Use a JSON object with one key per field.' }
		if (action === 'schema') {
			if (
				input.type !== 'object' ||
				!isObject(input.properties) ||
				!Object.values(input.properties).every(isObject) ||
				(input.required !== undefined && !Array.isArray(input.required)) ||
				(input.order !== undefined && !Array.isArray(input.order))
			) {
				return { error: 'Use an object schema with a properties map.' }
			}
			return { schema: input }
		}
		if (action === 'import' && source === 'step')
			return { fields: importFields(schema, input, selection) }
		if (editor) {
			const { values, undeclaredKeys, clearedKeys } = matchingValues(schema, input)
			const locked = editor.locked.filter((key) => Object.hasOwn(input, key))
			if (locked.length) return { error: `Remove protected fields — ${locked.join(', ')}` }
			if (undeclaredKeys.length) return { error: `Unknown fields — ${undeclaredKeys.join(', ')}` }
			if (clearedKeys.length) return { error: `Incompatible values — ${clearedKeys.join(', ')}` }
			return { values: { ...editor.retained, ...values } }
		}
		if (
			isObjectTooBig(input) ||
			isWindmillTooBigObject(input) ||
			input.reason === 'PREPROCESSOR_ARGS_ARE_DISCARDED'
		) {
			return { error: 'This example is too large or its inputs are unavailable.' }
		}
		const example = withoutInternalArgs(input)
		if (action === 'import') {
			const fields = importFields(schema, fieldsFromExample(example), selection)
			const testValues =
				source === 'json' || source === 'capture'
					? newFieldTestValues(fields, example, previewArgs.val ?? {})
					: undefined
			return { fields, canFill: !!testValues, values: fillNewFields ? testValues : undefined }
		}
		const fill = matchingValues(schema, example)
		return { fill, values: fill.values }
	}
	const preview = $derived(prepare(payload))
	const canApply = $derived(
		!editingSaved &&
			!!(
				preview?.schema ||
				preview?.fields?.changes.some((change) => change.selected) ||
				(source === 'step' && preview?.fields && connectFirstNode) ||
				(preview?.values && (editor || Object.keys(preview.values).length))
			)
	)

	function apply() {
		flushAllPendingEditorChanges()
		const changes = preview
		if (!canApply || !changes) return
		if (changes.schema) {
			flowStore.val.schema = changes.schema
			previewArgs.val = dropUndeclaredArgs(previewArgs.val, changes.schema).args
		}
		if (changes.fields) {
			flowStore.val.schema = changes.fields.next
			if (source === 'step') connectFirstNode?.()
		}
		if (changes.values) {
			previewArgs.val = { ...(editor ? {} : previewArgs.val), ...$state.snapshot(changes.values) }
		}
		if (session && (changes.schema || changes.values)) {
			session.inputSource = undefined
			session.inputRevision++
		}
		onClose()
	}
</script>

<Modal
	manageFocus
	{title}
	{description}
	class="w-full sm:max-w-xl"
	fitHeight
	enterConfirms={false}
	bind:open={
		() => true,
		(open) => {
			if (!open) onClose()
		}
	}
>
	<div class="flex flex-col gap-3">
		{#if action === 'schema' || editor}
			<div class="h-96">
				<JsonInputs
					initialCode={editor?.initialCode ?? JSON.stringify(schema, null, 2)}
					placeholder={editor
						? `Enter a JSON object of ${detailPage ? 'input' : 'test'} values`
						: 'Enter the JSON schema for this flow'}
					updateOnBlur={false}
					on:select={(e) => (payload = e.detail)}
				/>
			</div>
			{#if editor?.locked.length}
				<p class="text-xs text-secondary"
					>Locked or sensitive fields stay unchanged — {editor.locked.join(', ')}</p
				>
			{/if}
		{:else if capture}
			<div class="flex flex-wrap items-center justify-between gap-2">
				<span class="text-xs text-secondary">From a trigger event</span>
				{#if !disabled && !preview?.error}
					<Button
						variant="default"
						unifiedSize="sm"
						onClick={() => (action = action === 'fill' ? 'import' : 'fill')}
					>
						{action === 'fill' ? 'Import fields…' : 'Fill test inputs…'}
					</Button>
				{/if}
			</div>
		{:else}
			<ToggleButtonGroup
				ariaLabel="Input source"
				selected={source}
				onSelected={(value) => {
					source = value
					select(value, undefined)
					connectFirstNode = undefined
					editingSaved = false
				}}
				tabListClass="w-full [&>span]:grow"
				wrap
			>
				{#snippet children({ item })}
					{#each sources as option (option.value)}
						<ToggleButton {...option} size="sm" class="grow whitespace-nowrap" {item} />
					{/each}
				{/snippet}
			</ToggleButtonGroup>
			<div class="min-h-0 flex flex-col gap-2" class:h-60={source !== 'step'}>
				{#if source === 'runs' && session}
					<FlowRunHistory onPickInputs={(args) => select('runs', args)} />
				{:else if source === 'runs'}
					<HistoricInputs
						{workspace}
						runnableId={$initialPathStore ?? undefined}
						runnableType={$pathStore ? 'FlowPath' : undefined}
						on:select={(e) => select('runs', e.detail?.args)}
						limitPayloadSize
					/>
				{:else if source === 'saved'}
					<SavedInputsPicker
						{workspace}
						runnableId={sourcePath}
						runnableType={sourcePath ? 'FlowPath' : undefined}
						on:select={(e) => select('saved', e.detail)}
						on:isEditing={(e) => (editingSaved = e.detail)}
						previewArgs={previewArgs.val}
						noButton={action === 'import'}
						{isValid}
						limitPayloadSize
					/>
				{:else if source === 'capture'}
					<div class="flex items-center justify-between gap-2">
						<span class="text-xs text-secondary"
							>Events this flow’s triggers received while listening</span
						>
						{#if triggers && customUi?.triggers !== false}
							<Button
								variant="default"
								unifiedSize="sm"
								startIcon={{ icon: CaptureIcon }}
								onClick={() => {
									onClose()
									listenForEvent(selectionManager, triggers)
								}}
							>
								Listen for an event
							</Button>
						{/if}
					</div>
					<div class="min-h-0 flex-1">
						<CaptureTable
							path={$initialPathStore || fakeInitialPath}
							{workspace}
							on:select={(e) => select('capture', e.detail)}
							isFlow
							headless
							limitPayloadSize
						/>
					</div>
				{:else if source === 'json'}
					<JsonInputs
						on:select={(e) => select('json', e.detail)}
						updateOnBlur={false}
						placeholder={action !== 'fill'
							? 'Paste a JSON object to infer field names and types'
							: `Paste a JSON object with values to use for this ${detailPage ? 'run' : 'test'}`}
					/>
				{:else if source === 'step'}
					<FirstStepInputs
						on:connectFirstNode={({ detail }) => (connectFirstNode = detail.connectFirstNode)}
						on:select={(e) => select('step', e.detail)}
					/>
				{/if}
			</div>
		{/if}

		{#if preview?.error}
			<p class="text-xs text-red-600 dark:text-red-400" role="alert">{preview.error}</p>
		{/if}
		{#if preview?.fill}
			{@const { values, undeclaredKeys, clearedKeys, locked } = preview.fill}
			{@const matches = inputFields(safeInputs(values, schema), schema)}
			<div class="flex flex-col gap-1.5 text-xs break-words" aria-live="polite">
				{#if matches.length}
					{@const current = safeInputs(previewArgs.val ?? {}, schema)}
					<div class="font-medium">Values to fill</div>
					<div class="max-h-32 overflow-y-auto divide-y rounded-md border">
						{#each matches as { key, value } (key)}
							<div
								class="grid grid-cols-[minmax(0,1fr)_minmax(0,1fr)_auto_minmax(0,1fr)] items-center gap-2 px-3 py-1.5"
							>
								<span class="truncate">{key}</span>
								<span class="truncate text-right text-secondary"
									>{shortValue(current[key] ?? '') || '—'}</span
								>
								<ArrowRight size={12} class="text-hint" aria-hidden="true" />
								<span class="sr-only">to</span>
								<span class="truncate">{shortValue(value) || '—'}</span>
							</div>
						{/each}
					</div>
				{:else}
					<p>No matching fields to fill.</p>
				{/if}
				{#if clearedKeys.length}
					<p class="text-secondary">Skipped incompatible values — {clearedKeys.join(', ')}</p>
				{/if}
				{#if locked.length}
					<p class="text-secondary">Skipped locked fields — {locked.join(', ')}</p>
				{/if}
				{#if undeclaredKeys.length}
					<p class="text-secondary"
						>Skipped unknown fields — {undeclaredKeys.join(', ')}.{disabled
							? ''
							: ' Use Import fields to add them.'}</p
					>
				{/if}
			</div>
		{/if}
		{#if preview?.fields}
			{@const { changes } = preview.fields}
			{@const additions = changes.filter((change) => change.addition)}
			{@const conflicts = changes.filter((change) => !change.addition)}
			<div class="flex flex-col gap-2 text-xs" aria-live="polite">
				{#snippet rows(fields: typeof changes)}
					<div class="max-h-40 overflow-y-auto divide-y rounded-md border">
						{#each fields as field (field.id)}
							<label class="flex items-center gap-2 px-3 py-1.5 cursor-pointer">
								<Checkbox
									checked={field.selected}
									disabled={source === 'step' && field.addition}
									onChange={() => (selection[field.id] = !field.selected)}
								/>
								<span class="break-all flex-1">{field.label}</span>
								{#if !field.addition}
									<span class="text-secondary">{field.before ?? 'new'}</span>
									<ArrowRight size={12} class="text-hint" aria-hidden="true" />
									<span class="sr-only">to</span>
								{/if}
								<span class="text-secondary">{field.after}</span>
							</label>
						{/each}
					</div>
				{/snippet}
				{#if additions.length}
					<div class="font-medium">Fields to add</div>
					{@render rows(additions)}
					{#if preview.canFill}
						<label class="flex items-center gap-2 px-3 py-1 cursor-pointer">
							<Checkbox checked={fillNewFields} onChange={() => (fillNewFields = !fillNewFields)} />
							Also fill test inputs for new fields
						</label>
					{/if}
				{:else if !conflicts.length}
					<p class="text-secondary">No new or changed fields in this example.</p>
				{/if}
				{#if conflicts.length}
					<div class="flex">
						<Button
							variant="subtle"
							unifiedSize="sm"
							btnClasses="w-fit"
							startIcon={{ icon: reviewing ? ChevronDown : ChevronRight }}
							onClick={() => (reviewing = !reviewing)}
						>
							Review changed fields ({conflicts.length})
						</Button>
					</div>
					{#if reviewing}
						<p class="text-secondary"
							>Select changes to apply. Changing a type resets its default and validation rules.</p
						>
						{@render rows(conflicts)}
					{/if}
				{/if}
				{#if source === 'step'}
					<p>This will replace the first step’s input mappings with references to flow inputs.</p>
				{/if}
			</div>
		{/if}
	</div>
	{#snippet actions()}
		<Button unifiedSize="md" variant="accent" disabled={!canApply} onClick={apply}>
			{action === 'schema'
				? 'Save schema'
				: source === 'step'
					? 'Import and connect'
					: preview?.fields && preview.values
						? 'Import and fill test inputs'
						: editor
							? detailPage
								? 'Apply values'
								: 'Apply test values'
							: title}
		</Button>
	{/snippet}
</Modal>
