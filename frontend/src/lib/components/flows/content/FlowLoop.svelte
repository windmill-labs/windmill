<script lang="ts">
	import { getContext, tick, untrack } from 'svelte'
	import FlowCard from '../common/FlowCard.svelte'
	import type { FlowEditorContext } from '../types'
	import Toggle from '$lib/components/Toggle.svelte'
	import SimpleEditor from '$lib/components/SimpleEditor.svelte'

	import { Tab, Tabs } from '$lib/components/common'
	import { getStepPropPicker } from '../previousResults'

	import type { FlowModule, ForloopFlow, InputTransform } from '$lib/gen'
	import FlowLoopIterationPreview from '$lib/components/FlowLoopIterationPreview.svelte'
	import IteratorGen from '$lib/components/copilot/IteratorGen.svelte'
	import FlowRunSettings from './FlowRunSettings.svelte'
	import StepSettingsBadges from './StepSettingsBadges.svelte'
	import FlowModuleEarlyStop from './FlowModuleEarlyStop.svelte'
	import { logIterationLabel } from '../iterationLabelTelemetry'

	import { parallelismInput } from './parallelismInput'
	import InputTransformForm from '$lib/components/InputTransformForm.svelte'
	import FailureThresholdSetting from './FailureThresholdSetting.svelte'
	import PropPickerWrapper from '../propPicker/PropPickerWrapper.svelte'
	import type { PropPickerContext } from '$lib/components/prop_picker'
	import { useUiIntent } from '$lib/components/copilot/chat/flow/useUiIntent'
	import { emptySchema, emptyString } from '$lib/utils'
	import { slideDynamic } from '$lib/transitions'
	import { getFlowTestSession } from '../testing/flowTestSession.svelte'

	const { previewArgs, flowStateStore, flowStore, currentEditor } =
		getContext<FlowEditorContext>('FlowEditorContext')
	const session = getFlowTestSession()

	interface Props {
		mod: FlowModule
		parentModule: FlowModule | undefined
		previousModule: FlowModule | undefined
		noEditor: boolean
		enableAi?: boolean
	}

	let {
		mod = $bindable(),
		parentModule,
		previousModule,
		noEditor,
		enableAi = false
	}: Props = $props()

	let editor: SimpleEditor | undefined = $state(undefined)
	let runSettings: FlowRunSettings | undefined = $state(undefined)

	let parallelismSchema = $state(emptySchema())
	parallelismSchema.properties['parallelism'] = {
		type: 'integer'
	}

	// `array` keeps the field on the expression editor: an iterator is never a literal
	// the static input could hold, which is also why the type switch is hidden.
	let iteratorSchema = $state(emptySchema())
	iteratorSchema.properties['iterator'] = {
		type: 'array'
	}
	iteratorSchema.required = ['iterator']

	let iterationLabelSchema = $state(emptySchema())
	iterationLabelSchema.properties['iteration_label'] = {
		type: 'string'
	}

	// The form edits its `arg` in place, so an unset label is backed by this object and moved
	// onto the step once it holds an expression; an emptied label is removed from the step
	// rather than stored as an empty expression.
	let iterationLabelPlaceholder: InputTransform = $state({ type: 'javascript', expr: '' })
	let showIterationLabel = $state(
		mod.value.type === 'forloopflow' && mod.value.iteration_label != undefined
	)
	$effect(() => {
		if (mod.value.type !== 'forloopflow') return
		const label = mod.value.iteration_label
		if (label == undefined) {
			// The editor outlives the toggle by its exit transition and writes into the placeholder.
			if (!showIterationLabel) return
			const expr =
				iterationLabelPlaceholder.type === 'javascript' ? iterationLabelPlaceholder.expr : ''
			if (!emptyString(expr)) {
				untrack(() => {
					;(mod.value as ForloopFlow).iteration_label = { type: 'javascript', expr }
					iterationLabelPlaceholder = { type: 'javascript', expr: '' }
					logIterationLabel('set')
				})
			}
		} else if (label.type === 'javascript' && emptyString(label.expr)) {
			untrack(() => {
				;(mod.value as ForloopFlow).iteration_label = undefined
			})
		}
	})

	const parallelismArg = $derived(parallelismInput(mod.value as ForloopFlow))

	let localTab = $state('loop')
	// The tab is the one every step panel shares in the flow editor. A loop has no tab for a
	// step's inputs or result, which both show its first one, and "settings" counts only when
	// it was opened on this step.
	const selectedTab = $derived(
		!session
			? localTab
			: session.tab === 'settings' && session.settingsFor === mod.id
				? 'settings'
				: 'loop'
	)
	function selectTab(tab: string) {
		// A click on the tab already shown must not turn a shared "result" into "inputs".
		if (tab === selectedTab) return
		localTab = tab
		if (!session) return
		session.tab = tab === 'settings' ? 'settings' : 'inputs'
		if (tab === 'settings') session.settingsFor = mod.id
	}

	useUiIntent(`forloopflow-${mod.id}`, {
		openTab: async (tab) => {
			// Every setting the intent can name lives in the other tab, which only mounts
			// `runSettings` once selected.
			selectTab('settings')
			await tick()
			runSettings?.openSetting(tab)
		}
	})

	const propPickerContext = getContext<PropPickerContext>('PropPickerContext')
	const { flowPropPickerConfig } = propPickerContext
	flowPropPickerConfig.set(undefined)

	let stepPropPicker = $derived(
		getStepPropPicker(
			flowStateStore.val,
			parentModule,
			previousModule,
			mod.id,
			flowStore.val,
			previewArgs.val,
			false
		)
	)
	// The worker evaluates the label once per iteration, with the item as `flow_input.iter`:
	// what a step inside the loop reads, not what the iterator reads.
	let labelPropPicker = $derived(
		getStepPropPicker(
			flowStateStore.val,
			mod,
			previousModule,
			mod.id,
			flowStore.val,
			previewArgs.val,
			false
		)
	)

	let iteratorFieldFocused = $state(false)
	let iteratorGen: IteratorGen | undefined = $state(undefined)

	function setExpr(code: string) {
		if (mod.value.type === 'forloopflow') {
			mod.value.iterator = {
				type: 'javascript',
				expr: code
			}
		}
		editor?.setCode('')
		editor?.insertAtCursor(code)
	}

	$effect(() => {
		editor && (currentEditor as any).set({ type: 'iterator', editor, stepId: mod.id })
	})

	let suggestion: string | undefined = $state(undefined)

	// A loop with nothing to iterate over fails at runtime, and the step's own inputs
	// aren't schema-checked like a script's — so the field says it here.
	const iterator = $derived(
		mod.value.type === 'forloopflow' ? (mod.value as ForloopFlow).iterator : undefined
	)
	const iteratorMissing = $derived.by(() => {
		if (iterator == undefined) return true
		if (iterator.type === 'javascript') return emptyString(iterator.expr)
		if (iterator.type === 'static') return iterator.value == undefined
		return false
	})

	const ITERATOR_LABEL = 'Iterator expression'
	const ITERATOR_MISSING = 'An iterator expression is required for the loop to run.'
	const ITERATOR_TOOLTIP =
		'The JavaScript expression that will be evaluated to get the list of items to iterate over. Example: ["banana", "apple", flow_input.my_fruit].'
	const ITERATION_LABEL_TOOLTIP =
		'Evaluated for each iteration to name it in the run viewer and the iteration picker, e.g. flow_input.iter.value.name. A failing expression only leaves the iteration unnamed.'
	const FAILURE_THRESHOLD_TOOLTIP =
		'Fail the loop, and the flow with it, once this many iterations have failed. A number, or an expression evaluated when the loop starts, e.g. Math.ceil(flow_input.targets.length * 0.1). A parallel loop cancels the iterations not started yet, including those held back by the concurrency limit, and lets the running ones finish: limit concurrent iterations to bound how many are running at that point.'
	const DEFAULT_PARALLELISM = 4
	const PARALLELISM_LABEL = 'Limit concurrent iterations'
	const SQUASH_PARALLEL_CONFLICT =
		'Squash and Run in parallel are mutually exclusive: squashing runs every iteration in sequence on a single worker. Turn the other one off to use this.'
	const PARALLELISM_TOOLTIP =
		'Cap how many iterations run at once, so a huge loop does not flood the workers. Without a cap every iteration starts at once.'

	const parallelismCapped = $derived(
		mod.value.type === 'forloopflow' && mod.value.parallelism != undefined
	)
	// Changes only when the cap appears (toggle, undo, AI edit): the form seeds its
	// static/expression mode once, so a new value needs a fresh form. Removing the cap must not
	// remount it, or the old form slides its input out next to the new collapsed one and the
	// header shows twice.
	let capAppearances = 0
	let wasCapped = false
	const parallelismFormKey = $derived.by(() => {
		if (parallelismCapped && !wasCapped) capAppearances++
		wasCapped = parallelismCapped
		return capAppearances
	})
</script>

{#snippet parallelismToggle()}
	<Toggle
		size="xs"
		textClass="text-xs font-normal text-primary"
		checked={parallelismCapped}
		on:change={({ detail }) => {
			;(mod.value as ForloopFlow).parallelism = detail
				? { type: 'static', value: DEFAULT_PARALLELISM }
				: undefined
		}}
		options={{
			right: PARALLELISM_LABEL,
			rightTooltip: PARALLELISM_TOOLTIP,
			rightDocumentationLink: 'https://www.windmill.dev/docs/flows/flow_loops'
		}}
	/>
{/snippet}

<FlowCard {noEditor} title="For each item" flowModuleValue={mod.value} bind:summary={mod.summary}>
	{#snippet header()}
		{#if mod.value.type === 'forloopflow'}
			<FlowLoopIterationPreview {mod} />
		{/if}
	{/snippet}
	<div class="flex h-full min-h-0 flex-col">
		{#if mod.value.type === 'forloopflow'}
			<Tabs bind:selected={() => selectedTab, selectTab} wrapperClass="shrink-0">
				<Tab value="loop" label="Loop" />
				<Tab value="settings" label="Run settings">
					{#snippet extra()}
						<StepSettingsBadges flowModule={mod} />
					{/snippet}
				</Tab>
			</Tabs>

			<div
				class="flex min-h-0 flex-1 flex-col gap-8 overflow-auto p-4"
				style="scrollbar-gutter: stable"
			>
				{#if selectedTab === 'loop'}
					<section>
						<PropPickerWrapper
							dropdown
							noPadding
							pickableProperties={stepPropPicker.pickableProperties}
						>
							<InputTransformForm
								bind:arg={
									() => (mod.value as ForloopFlow).iterator,
									(v) => {
										;(mod.value as ForloopFlow).iterator = v
									}
								}
								argName="iterator"
								noNewFlowInput
								label={ITERATOR_LABEL}
								headerTooltip={ITERATOR_TOOLTIP}
								error={iteratorMissing ? ITERATOR_MISSING : undefined}
								schema={iteratorSchema}
								noDynamicToggle
								sourceView
								extraLib={stepPropPicker.extraLib}
								pickableProperties={stepPropPicker.pickableProperties}
								previousModuleId={previousModule?.id}
								bind:suggestion
								bind:focused={iteratorFieldFocused}
								aiOnKeyUp={iteratorGen?.onKeyUp}
								bind:editor
							>
								{#snippet aiGen()}
									{#if enableAi}
										<IteratorGen
											bind:this={iteratorGen}
											focused={iteratorFieldFocused}
											arg={(mod.value as ForloopFlow).iterator}
											on:showExpr={(e) => (suggestion = e.detail || undefined)}
											on:setExpr={(e) => setExpr(e.detail)}
											pickableProperties={stepPropPicker.pickableProperties}
										/>
									{/if}
								{/snippet}
							</InputTransformForm>
						</PropPickerWrapper>
					</section>
					<section class="flex flex-col gap-6">
						<div class="flex flex-col gap-2">
							<Toggle
								size="xs"
								textClass="text-xs font-normal text-primary"
								bind:checked={
									() => (mod.value as ForloopFlow).skip_failures ?? true,
									(checked) => ((mod.value as ForloopFlow).skip_failures = checked)
								}
								on:change={({ detail }) => {
									if (!detail) (mod.value as ForloopFlow).failure_threshold = undefined
								}}
								options={{
									right: 'Skip failures',
									rightTooltip:
										'If disabled, the flow will fail as soon as one of the iteration fail. Otherwise, the error will be collected as the result of the iteration. Regardless of this setting, if a flow level error handler is defined, it will process the error. (Workspace error handlers will NOT be used to process errors if enabled.)',
									rightDocumentationLink: 'https://www.windmill.dev/docs/flows/flow_loops'
								}}
							/>
							{#if mod.value.skip_failures !== false}
								<div class="pl-9" transition:slideDynamic>
									<FailureThresholdSetting
										bind:mod
										{parentModule}
										{previousModule}
										tooltip={FAILURE_THRESHOLD_TOOLTIP}
										documentationLink="https://www.windmill.dev/docs/flows/flow_loops"
									/>
								</div>
							{/if}
						</div>
						<Toggle
							size="xs"
							textClass="text-xs font-normal text-primary"
							bind:checked={
								() => (mod.value as ForloopFlow).squash ?? false,
								(value) => ((mod.value as ForloopFlow).squash = value)
							}
							disabled={mod.value.parallel}
							options={{
								title: mod.value.parallel ? SQUASH_PARALLEL_CONFLICT : undefined,
								right: 'Squash',
								rightTooltip:
									'Squashing a for loop runs all iterations on the same worker, using a single runner per step for the entire loop. This eliminates cold starts between iterations for supported languages (Bun, Deno, and Python). It is ignored on workers that run jobs in nsjail, and when the flow, the loop or one of its steps restricts its job token: each iteration then runs as a regular job.',
								rightDocumentationLink: 'https://www.windmill.dev/docs/flows/flow_loops'
							}}
						/>
						<!-- Its own group: the setting's input belongs to the toggle above it, not
						     24px away like the next setting. -->
						<div class="flex flex-col gap-2">
							<Toggle
								size="xs"
								textClass="text-xs font-normal text-primary"
								bind:checked={
									() => (mod.value as ForloopFlow).parallel ?? false,
									(value) => ((mod.value as ForloopFlow).parallel = value)
								}
								on:change={({ detail }) => {
									// An absent `parallelism` means "no cap" to the worker, so switching
									// parallelism on must not seed one — the cap below is opted into.
									if (!detail) (mod.value as ForloopFlow).parallelism = undefined
								}}
								disabled={mod.value.squash}
								options={{
									title: mod.value.squash ? SQUASH_PARALLEL_CONFLICT : undefined,
									right: 'Run in parallel',
									rightTooltip: 'Run the iterations concurrently instead of one after the other.',
									rightDocumentationLink: 'https://www.windmill.dev/docs/flows/flow_loops'
								}}
							/>
							{#if mod.value.parallel}
								<div class="pl-9" transition:slideDynamic>
									<PropPickerWrapper
										dropdown
										noPadding
										pickableProperties={stepPropPicker.pickableProperties}
									>
										{#key parallelismFormKey}
											<InputTransformForm
												bind:arg={
													() => parallelismArg,
													(v) => {
														;(mod.value as ForloopFlow).parallelism = v
													}
												}
												argName="parallelism"
												noNewFlowInput
												collapsed={!parallelismCapped}
												header={parallelismToggle}
												schema={parallelismSchema}
												argExtra={{ min: 1, step: 1 }}
												animateAppear
												extraLib={stepPropPicker.extraLib}
												pickableProperties={stepPropPicker.pickableProperties}
												previousModuleId={previousModule?.id}
											/>
										{/key}
									</PropPickerWrapper>
								</div>
							{/if}
						</div>

						<div class="flex flex-col gap-2">
							<Toggle
								size="xs"
								textClass="text-xs font-normal text-primary"
								bind:checked={showIterationLabel}
								on:change={({ detail }) => {
									if (detail) {
										iterationLabelPlaceholder = { type: 'javascript', expr: '' }
									} else {
										;(mod.value as ForloopFlow).iteration_label = undefined
									}
								}}
								options={{
									right: 'Custom iteration labels',
									rightTooltip: ITERATION_LABEL_TOOLTIP
								}}
							/>
							{#if showIterationLabel}
								<div class="pl-9" transition:slideDynamic>
									<PropPickerWrapper
										dropdown
										noPadding
										pickableProperties={labelPropPicker.pickableProperties}
									>
										<InputTransformForm
											bind:arg={
												() =>
													(mod.value as ForloopFlow).iteration_label ?? iterationLabelPlaceholder,
												(v) => {
													;(mod.value as ForloopFlow).iteration_label = v
												}
											}
											argName="iteration_label"
											noNewFlowInput
											label="Label expression"
											schema={iterationLabelSchema}
											noDynamicToggle
											sourceView
											extraLib={labelPropPicker.extraLib}
											pickableProperties={labelPropPicker.pickableProperties}
											previousModuleId={previousModule?.id}
										/>
									</PropPickerWrapper>
								</div>
							{/if}
						</div>

						<FlowModuleEarlyStop blocks="stop-after" bind:flowModule={mod} />
					</section>
				{:else}
					<FlowRunSettings
						embedded
						loopSubset
						earlyStopBlocks="all-iters"
						bind:this={runSettings}
						bind:flowModule={mod}
						{parentModule}
						{previousModule}
						selectedId={mod.id}
					/>
				{/if}
			</div>
		{/if}
	</div>
</FlowCard>
