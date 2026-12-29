<script lang="ts">
	import { Tab, Tabs } from '$lib/components/common'
	import Toggle from '$lib/components/Toggle.svelte'
	import InputTransformForm from '$lib/components/InputTransformForm.svelte'
	import type SimpleEditor from '$lib/components/SimpleEditor.svelte'
	import { useUiIntent } from '$lib/components/copilot/chat/flow/useUiIntent'
	import type { FlowModule, TryCatch } from '$lib/gen'
	import { emptySchema } from '$lib/utils'
	import { getContext, tick } from 'svelte'
	import FlowCard from '../common/FlowCard.svelte'
	import PropPickerWrapper from '../propPicker/PropPickerWrapper.svelte'
	import { ERROR_LIB, getStepPropPicker } from '../previousResults'
	import type { FlowEditorContext } from '../types'
	import FlowRunSettings from './FlowRunSettings.svelte'
	import StepSettingsBadges from './StepSettingsBadges.svelte'

	interface Props {
		flowModule: FlowModule
		previousModule: FlowModule | undefined
		parentModule: FlowModule | undefined
		noEditor: boolean
	}

	let { flowModule = $bindable(), previousModule, parentModule, noEditor }: Props = $props()

	const { previewArgs, flowStateStore, flowStore } =
		getContext<FlowEditorContext>('FlowEditorContext')

	let value = $derived(flowModule.value as TryCatch)
	let hasCondition = $derived(value.catch_if != undefined)

	// The form reads and writes `arg.expr` in place, where the condition is a bare string.
	const condition = {
		get expr() {
			return value.catch_if ?? ''
		},
		set expr(expr: string) {
			value.catch_if = expr
		}
	}

	let editor: SimpleEditor | undefined = $state(undefined)

	// The condition is a bare string, so the form is told its kind through `argType` rather
	// than inferring one from the value.
	let schema = $state(emptySchema())
	schema.properties['catch_if'] = { type: 'boolean' }

	let stepPropPicker = $derived(
		getStepPropPicker(
			flowStateStore.val,
			parentModule,
			previousModule,
			flowModule.id,
			flowStore.val,
			previewArgs.val,
			false
		)
	)

	let runSettings: FlowRunSettings | undefined = $state(undefined)
	let selectedTab = $state('catch')

	useUiIntent(`trycatch-${flowModule.id}`, {
		openTab: async (tab) => {
			selectedTab = 'settings'
			await tick()
			runSettings?.openSetting(tab)
		}
	})
</script>

{#snippet conditionToggle()}
	<Toggle
		size="xs"
		textClass="text-xs font-normal text-primary"
		checked={hasCondition}
		on:change={() => {
			value.catch_if = hasCondition ? undefined : `error.name === 'RateLimited'`
		}}
		options={{
			right: 'Only catch some errors',
			rightTooltip:
				'Catch runs when the expression returns true. Otherwise this step fails with the error, like any other step.'
		}}
	/>
{/snippet}

<div class="h-full" id="flow-editor-try-catch-wrapper">
	<FlowCard
		{noEditor}
		title="Try/catch"
		subtitle="If a step in Try fails, the steps in Catch run and the flow continues. The result of this step is the result of Try, or of Catch if it ran."
	>
		<div class="flex h-full min-h-0 flex-col">
			<Tabs bind:selected={selectedTab} wrapperClass="shrink-0">
				<Tab value="catch" label="Errors to catch" />
				<Tab value="settings" label="Run settings">
					{#snippet extra()}
						<StepSettingsBadges {flowModule} />
					{/snippet}
				</Tab>
			</Tabs>

			<div
				class="flex min-h-0 flex-1 flex-col gap-6 overflow-auto p-4"
				style="scrollbar-gutter: stable"
			>
				{#if selectedTab === 'catch'}
					<ul class="flex flex-col gap-2 text-xs text-secondary">
						<li>
							<span class="font-semibold text-emphasis">A step in Try fails</span>, after its own
							retries if it has any: Catch runs, and its steps can read the error as
							<code>error</code>. The flow then continues.
						</li>
						<li>
							<span class="font-semibold text-emphasis"
								>A step in Catch fails, or the error is not one you catch</span
							>: this step fails with that error and the flow stops, unless "Continue on error" is
							on in the run settings. The flow's error handler then runs, if there is one.
						</li>
						<li>
							<span class="font-semibold text-emphasis">Never caught</span>: cancelled runs, flow
							timeouts, worker crashes and out of memory kills.
						</li>
					</ul>
					<PropPickerWrapper
						sidePane
						error
						flow_input={stepPropPicker.pickableProperties.flow_input}
						notSelectable
						pickableProperties={stepPropPicker.pickableProperties}
						on:select={({ detail }) => {
							editor?.insertAtCursor(detail)
							editor?.focus()
						}}
					>
						<InputTransformForm
							arg={hasCondition ? condition : undefined}
							argName="catch_if"
							argType="javascript"
							collapsed={!hasCondition}
							animateAppear
							header={conditionToggle}
							noDynamicToggle
							{schema}
							previousModuleId={previousModule?.id}
							pickableProperties={stepPropPicker.pickableProperties}
							extraLib={stepPropPicker.extraLib +
								(stepPropPicker.pickableProperties.hasCaughtError ? '' : ERROR_LIB)}
							bind:editor
						/>
					</PropPickerWrapper>
				{:else}
					<FlowRunSettings
						embedded
						loopSubset
						bind:this={runSettings}
						bind:flowModule
						{parentModule}
						{previousModule}
						selectedId={flowModule.id}
					/>
				{/if}
			</div>
		</div>
	</FlowCard>
</div>
