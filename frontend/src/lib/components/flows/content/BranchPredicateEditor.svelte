<script lang="ts">
	import type { FlowModule } from '$lib/gen'
	import { getContext, tick, untrack } from 'svelte'
	import { ChevronDown, CodeXml, ListChecks, Pencil } from 'lucide-svelte'
	import { expressionView } from '../expressionView.svelte'
	import type { Schema } from '$lib/common'
	import { Button } from '$lib/components/common'
	import { focusInputField } from '$lib/components/schema/inputField'
	import Select from '$lib/components/select/Select.svelte'
	import TextInput from '$lib/components/text_input/TextInput.svelte'
	import {
		comparisonExpr,
		comparisonFields,
		operators,
		parseComparison,
		type Comparison
	} from './branchComparison'
	import { getStepPropPicker } from '../previousResults'
	import { getFlowTestSession } from '../testing/flowTestSession.svelte'
	import { runLabel } from '../testing/runLabel'
	import { collectFlowNodes } from '../flowTree'
	import type { FlowEditorContext } from '../types'
	import InputTransformForm from '$lib/components/InputTransformForm.svelte'
	import PredicateGen from '$lib/components/copilot/PredicateGen.svelte'
	import PropPickerWrapper from '../propPicker/PropPickerWrapper.svelte'
	import type SimpleEditor from '$lib/components/SimpleEditor.svelte'
	import { emptySchema } from '$lib/utils'

	interface Props {
		branch: {
			summary?: string
			expr: string
			modules: Array<FlowModule>
		}
		parentModule: FlowModule
		previousModule: FlowModule | undefined
		enableAi?: boolean
	}

	let { branch, parentModule, previousModule, enableAi = false }: Props = $props()

	let editor: SimpleEditor | undefined = $state(undefined)

	// The predicate is a bare string on `branch`, so the form is told its kind through
	// `argType` rather than inferring one from the value.
	let predicateSchema = $state(emptySchema())
	predicateSchema.properties['expr'] = { type: 'boolean' }

	const session = getFlowTestSession()
	const { previewArgs, flowStateStore, flowStore, selectionManager } =
		getContext<FlowEditorContext>('FlowEditorContext')

	let stepPropPicker = $derived(
		getStepPropPicker(
			flowStateStore.val,
			parentModule,
			previousModule,
			parentModule.id,
			flowStore.val,
			previewArgs.val,
			false
		)
	)

	const id = $props.id()
	const parsed = $derived(parseComparison(branch.expr))
	const fields = $derived(
		comparisonFields(
			(flowStore.val.schema as Schema | undefined)?.properties,
			stepPropPicker.pickableProperties.priorIds,
			parsed,
			Object.fromEntries(
				collectFlowNodes(flowStore.val.value).map(({ module }) => [module.id, module.summary])
			)
		)
	)
	const canCompare = $derived(
		parsed
			? fields.some((field) => field.value === parsed.path && field.kind === parsed.kind)
			: branch.expr === 'false' && fields.length > 0
	)
	// Undefined follows the browser's expression preference. A custom expression starts
	// pinned to code so that typing it into a comparison does not swap the editor away.
	let localCode = $state<boolean | undefined>(untrack(() => (canCompare ? undefined : true)))
	const showCode = $derived(localCode ?? expressionView.val === 'javascript')
	let draft = $derived(parsed)
	let open = $state({ field: false, operator: false, value: false })
	const choices = $derived(
		operators.filter(({ value }) => draft?.kind === 'number' || value === '===' || value === '!==')
	)
	const pending = $derived(draft && comparisonExpr(draft) !== branch.expr)
	const invalidNumber = $derived(pending && draft?.kind === 'number' && draft.text !== '')

	function registerPending(container: HTMLElement) {
		const focus = async () => {
			selectionManager.selectId(selectionManager.getSelectedId(), { openPanel: true })
			await tick()
			container.scrollIntoView({ block: 'nearest' })
			container.querySelector<HTMLElement>('input:not([type="hidden"]), [role="combobox"]')?.focus()
		}
		session?.unfinishedConditions.add(focus)
		return () => session?.unfinishedConditions.delete(focus)
	}

	const example = $derived.by(() => {
		if (!parsed || pending || parsed.kind !== 'number') return
		const [, key, property] = parsed.path.split('.')
		const sample = property
			? stepPropPicker.pickableProperties.priorIds[key]?.[property]
			: previewArgs.val[key]
		if (!Number.isFinite(sample)) return
		const matches = operators
			.find((op) => op.value === parsed.operator)
			?.matches(sample, Number(parsed.text))
		const job = session?.job
		const previous = property ? undefined : job?.args?.[key]
		const differs = job && Number.isFinite(previous) && previous !== sample
		const changed = job && session?.editedSteps?.changed.has(parentModule.id)
		const change = changed && session?.changeSinceRun(parentModule.id)
		const label = property ? 'Step result' : differs || changed ? 'Draft input' : 'Test input'
		return {
			input:
				!property &&
				session &&
				!flowStore.val.value.chat_input_enabled &&
				!flowStore.val.schema?.properties?.[key]?.disabled
					? key
					: undefined,
			preview: `${label} ${sample} · ${matches ? 'Matches' : 'Does not match'}`,
			explanation:
				job && (differs || changed)
					? [
							differs && `Run ${runLabel(job)} used ${previous}.`,
							changed &&
								`Since ${differs ? 'that run' : runLabel(job)} · ${change || 'Step changed'}`
						]
							.filter(Boolean)
							.join(' ')
					: undefined
		}
	})

	async function editInput(name: string) {
		if (!session?.checkPendingEdits()) return
		selectionManager.selectId('Input', { openPanel: true })
		await tick()
		focusInputField(session.inputForm?.().element, name)
	}

	function update(next: Comparison) {
		draft = next
		const expr = comparisonExpr(next)
		if (expr !== undefined) branch.expr = expr
	}

	function chooseField(path: string | undefined) {
		const field = fields.find((item) => item.value === path)
		if (!field) return
		if (draft && field.kind === draft.kind) update({ ...draft, path: field.value })
		else draft = { path: field.value, kind: field.kind, operator: '===', text: '' }
	}
</script>

{#snippet aiGen()}
	{#if enableAi}
		<PredicateGen
			moduleId={parentModule.id}
			on:setExpr={(e) => {
				branch.expr = e.detail
				// Monaco owns its buffer once mounted. Updating the branch alone leaves it stale.
				editor?.setCode(e.detail)
			}}
			on:updateSummary={(e) => {
				if (!branch.summary) branch.summary = e.detail
			}}
			pickableProperties={stepPropPicker.pickableProperties}
		/>
	{/if}
{/snippet}

{#if !showCode && canCompare}
	<div class="group flex flex-col gap-1">
		<div class="flex items-center gap-2">
			<label for="{id}-field" class="grow text-xs font-semibold text-emphasis"
				>Run this branch if</label
			>
			{@render aiGen()}
			<Button
				unifiedSize="xs"
				variant="subtle"
				startIcon={{ icon: CodeXml }}
				onClick={() => (localCode = true)}>JavaScript</Button
			>
		</div>
		<div
			class="flex flex-wrap gap-2"
			onkeydowncapture={(event) => {
				if (event.key === 'Escape' && Object.values(open).some(Boolean)) {
					event.preventDefault()
					event.stopPropagation()
				}
				if (event.key === 'Tab' || event.key === 'Escape') {
					open = { field: false, operator: false, value: false }
				}
			}}
		>
			<div class="min-w-0 grow basis-40" onfocusin={() => (open.field = true)}>
				<Select
					id="{id}-field"
					bind:open={open.field}
					RightIcon={ChevronDown}
					size="sm"
					placeholder="Choose a field"
					items={fields}
					bind:value={() => draft?.path, chooseField}
				/>
			</div>
			<div class="min-w-0 grow basis-36" onfocusin={() => (open.operator = true)}>
				<label for="{id}-operator" class="sr-only">Comparison</label>
				<Select
					id="{id}-operator"
					bind:open={open.operator}
					RightIcon={ChevronDown}
					size="sm"
					items={choices}
					disabled={!draft}
					bind:value={
						() => draft?.operator ?? '===',
						(operator) => draft && operator && update({ ...draft, operator })
					}
				/>
			</div>
			<div
				class="min-w-0 grow basis-20"
				{@attach pending ? registerPending : undefined}
				onfocusin={() => (open.value = draft?.kind === 'boolean')}
			>
				<label for="{id}-value" class="sr-only">Comparison value</label>
				{#if draft?.kind === 'boolean'}
					<Select
						id="{id}-value"
						bind:open={open.value}
						RightIcon={ChevronDown}
						size="sm"
						placeholder="Value"
						items={[{ value: 'true' }, { value: 'false' }]}
						bind:value={() => draft?.text, (text) => draft && text && update({ ...draft, text })}
					/>
				{:else}
					<TextInput
						size="sm"
						class="w-full"
						error={invalidNumber}
						inputProps={{
							id: `${id}-value`,
							placeholder:
								draft?.kind === 'number' ? 'Number' : draft && !pending ? 'Empty text' : 'Value',
							inputmode: draft?.kind === 'number' ? 'decimal' : 'text',
							disabled: !draft
						}}
						bind:value={
							() => draft?.text ?? '', (text) => draft && update({ ...draft, text: String(text) })
						}
					/>
				{/if}
			</div>
		</div>
		{#if pending}
			<div class="flex items-center justify-between gap-1">
				<p class="text-2xs {invalidNumber ? 'text-error' : 'text-secondary'}">
					{draft?.kind === 'number' ? 'Enter a number' : 'Choose a value'} to apply this condition.
				</p>
				<Button unifiedSize="xs" variant="subtle" onClick={() => (draft = parsed)}>Discard</Button>
			</div>
		{:else if branch.expr === 'false'}
			<p class="text-2xs text-secondary">This branch is skipped until you set a condition.</p>
		{:else if example}
			<div class="text-2xs text-secondary">
				{#if example.input}
					{@const name = example.input}
					<Button
						variant="subtle"
						unifiedSize="2xs"
						wrapperClasses="-ml-1 w-fit"
						endIcon={{ icon: Pencil }}
						title="Edit test input {name}"
						aria-label="{example.preview}. Edit test input {name}"
						onClick={() => editInput(name)}
					>
						{example.preview}
					</Button>
				{:else}
					{example.preview}
				{/if}
				{#if example.explanation}
					<span class="block">{example.explanation}</span>
				{/if}
			</div>
		{/if}
	</div>
{:else}
	<PropPickerWrapper dropdown noPadding pickableProperties={stepPropPicker.pickableProperties}>
		<!-- `branch` itself is the arg: the form reads and writes `arg.expr` in place, which
	     is exactly where the predicate lives. Its other keys are inert here. A pick fills the
	     word at the cursor: connecting would replace the whole condition with one value. -->
		<InputTransformForm
			bind:arg={branch}
			argName="expr"
			argType="javascript"
			label="Run this branch if"
			headerTooltip="The step returns the result of the first matching branch."
			hint={branch.expr === 'false' && !fields.length
				? 'Add a flow input or test an earlier step to compare fields.'
				: undefined}
			{aiGen}
			noDynamicToggle
			noConnect
			schema={predicateSchema}
			previousModuleId={previousModule?.id}
			pickableProperties={stepPropPicker.pickableProperties}
			extraLib={stepPropPicker.extraLib}
			bind:editor
		>
			{#snippet labelExtra()}
				{#if canCompare}
					<Button
						unifiedSize="xs"
						variant="subtle"
						wrapperClasses="ml-1"
						startIcon={{ icon: ListChecks }}
						onClick={() => (localCode = false)}>Guided</Button
					>
				{/if}
			{/snippet}
		</InputTransformForm>
	</PropPickerWrapper>
{/if}
