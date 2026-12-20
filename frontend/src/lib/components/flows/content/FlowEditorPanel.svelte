<script lang="ts">
	import { getContext } from 'svelte'
	import type { FlowEditorContext } from '../types'
	import FlowModuleWrapper from './FlowModuleWrapper.svelte'
	import { moduleSlot, savedModuleById } from '../moduleSlot'
	import FlowSettings from './FlowSettings.svelte'
	import FlowStart from './FlowStart.svelte'
	import FlowInput from './FlowInput.svelte'
	import FlowFailureModule from './FlowFailureModule.svelte'
	import FlowCard from '../common/FlowCard.svelte'
	import FlowErrorHandlerItem from '../map/FlowErrorHandlerItem.svelte'
	import FlowEnvironmentVariables from './FlowEnvironmentVariables.svelte'
	import type { FlowModule, Flow, Job } from '$lib/gen'
	import FlowPreprocessorModule from './FlowPreprocessorModule.svelte'
	import { insertNewPreprocessorModule } from '../flowStateUtils.svelte'
	import TriggersEditor from '../../triggers/TriggersEditor.svelte'
	import type { Trigger } from '$lib/components/triggers/utils'
	import { computeMissingInputWarnings } from '../missingInputWarnings'
	import FlowResult from './FlowResult.svelte'
	import ExpandedSubflowStep from './ExpandedSubflowStep.svelte'
	import type { StateStore } from '$lib/utils'
	import FlowSelectionPanel from './FlowSelectionPanel.svelte'
	import {
		resolveSelectedModuleIds,
		locateModules,
		areContiguousSiblings
	} from '../multiSelectUtils'
	import { FLOW_OVERVIEW_ID } from '$lib/components/graph/selectionUtils.svelte'
	import FlowRunOverview from '../testing/FlowRunOverview.svelte'
	import ViewedRunStep from '../testing/ViewedRunStep.svelte'
	import { getFlowTestSession } from '../testing/flowTestSession.svelte'
	import { findModuleInFlow } from '../flowTree'

	interface Props {
		noEditor?: boolean
		enableAi?: boolean
		newFlow?: boolean
		disabledFlowInputs?: boolean
		savedFlow?:
			| (Flow & {
					draft?: Flow | undefined
			  })
			| undefined
		onDeployTrigger?: (trigger: Trigger) => void
		forceTestTab?: Record<string, boolean>
		highlightArg?: Record<string, string | undefined>
		onTestFlow?: (conversationId?: string) => Promise<string | undefined>
		job?: Job
		isOwner?: boolean
		suspendStatus?: StateStore<Record<string, { job: Job; nb: number }>>
		onOpenDetails?: () => void
		previewOpen?: boolean
		flowModuleSchemaMap?: import('../map/FlowModuleSchemaMap.svelte').default
	}

	let {
		noEditor = false,
		enableAi = false,
		newFlow = false,
		disabledFlowInputs = false,
		savedFlow = undefined,
		onDeployTrigger = () => {},
		forceTestTab,
		highlightArg,
		onTestFlow,
		job,
		isOwner,
		suspendStatus,
		onOpenDetails,
		previewOpen = false,
		flowModuleSchemaMap = undefined
	}: Props = $props()

	const {
		start,
		selectionManager,
		flowStore,
		flowStateStore,
		flowInputsStore,
		pathStore,
		initialPathStore,
		deployedPath,
		fakeInitialPath,
		previewArgs,
		flowInputEditorState,
		stepsInputArgs
	} = getContext<FlowEditorContext>('FlowEditorContext')

	const selectedId = $derived(selectionManager.getSelectedId())

	// Undefined on the dev pages, which mount this panel outside a flow editor: with no run to
	// show, nothing selected opens the settings there.
	const testSession = getFlowTestSession()

	function checkDup(modules: FlowModule[]): string | undefined {
		let seenModules: string[] = []
		for (const m of modules) {
			if (seenModules.includes(m.id)) {
				console.error(`Duplicate module id: ${m.id}`)
				return m.id
			}
			seenModules.push(m.id)
		}
	}

	$effect(() => {
		computeMissingInputWarnings(flowStore, flowStateStore.val, flowInputsStore)
	})

	// Derived state for multi-select operations in the side panel
	let resolvedModuleIds = $derived(
		resolveSelectedModuleIds(selectionManager.selectedIds, flowStore.val.value.modules ?? [])
	)
	let canMoveSelected = $derived(
		resolvedModuleIds.length > 0 &&
			areContiguousSiblings(locateModules(resolvedModuleIds, flowStore.val.value.modules ?? []))
	)
</script>

{#if testSession?.viewing}
	<!-- A run opened from Run history: its steps as they ran, and everything else as the run. -->
	{@const ran = testSession.job?.raw_flow}
	{#if selectedId && ran && findModuleInFlow(ran, selectedId)}
		<ViewedRunStep stepId={selectedId} {noEditor} />
	{:else}
		<FlowRunOverview {noEditor} />
	{/if}
{:else if selectionManager && selectionManager.selectedIds.length > 1}
	<FlowSelectionPanel
		{selectionManager}
		{noEditor}
		onDeleteSelected={() => flowModuleSchemaMap?.deleteMultiple(resolvedModuleIds)}
		onDuplicateSelected={() => flowModuleSchemaMap?.duplicateMultiple(resolvedModuleIds)}
		onMoveSelected={() => flowModuleSchemaMap?.moveMultiple(resolvedModuleIds)}
		onCreateGroup={() => flowModuleSchemaMap?.createGroup(selectionManager.selectedIds)}
		{canMoveSelected}
		resolvedCount={resolvedModuleIds.length}
	/>
{:else if selectedId === FLOW_OVERVIEW_ID && testSession}
	{#if start && !noEditor && !testSession.runId && (newFlow || !testSession.hasInputs) && !flowStore.val.value.chat_input_enabled && !flowStore.val.value.modules.length}
		<FlowStart {start} {disabledFlowInputs} {newFlow} />
	{:else}
		<FlowRunOverview {noEditor} {flowModuleSchemaMap} disabledInputs={disabledFlowInputs} />
	{/if}
{:else if selectedId?.startsWith('settings') || selectedId === FLOW_OVERVIEW_ID}
	<FlowSettings {enableAi} {noEditor} {selectedId} {newFlow} />
{:else if selectedId === 'Input' && testSession && !flowStore.val.value.chat_input_enabled}
	<!-- Flow details holds the inputs, fields and test values, in its Inputs row. A chat flow's
	     inputs keep their own panel, beside its chat. -->
	<FlowRunOverview
		{noEditor}
		{flowModuleSchemaMap}
		disabledInputs={disabledFlowInputs}
		openInputs
	/>
{:else if selectedId === 'Input'}
	{#key testSession?.inputRevision}
		<FlowInput
			{noEditor}
			disabled={disabledFlowInputs}
			on:applyArgs
			{onTestFlow}
			{previewOpen}
			{flowModuleSchemaMap}
		/>
	{/key}
{:else if selectedId === 'Result'}
	{#if testSession?.visibleRunId}
		<FlowRunOverview {noEditor} />
	{:else if testSession}
		<FlowResult {noEditor} />
	{:else}
		<FlowResult {noEditor} {job} {isOwner} {suspendStatus} {onOpenDetails} />
	{/if}
{:else if selectedId === 'constants'}
	<FlowEnvironmentVariables {noEditor} />
{:else if selectedId === 'failure'}
	{#if testSession && !noEditor && !flowStore.val.value.failure_module}
		<FlowCard
			{noEditor}
			title="Error handler"
			subtitle="Choose a script to run if this flow fails."
		>
			<div class="h-full min-h-0 px-4 py-2">
				<FlowErrorHandlerItem inline small disableAi={!enableAi} on:generateStep />
			</div>
		</FlowCard>
	{:else}
		<FlowFailureModule {noEditor} savedModule={savedFlow?.value.failure_module} />
	{/if}
{:else if selectedId === 'preprocessor'}
	<FlowPreprocessorModule {noEditor} savedModule={savedFlow?.value.preprocessor_module} />
{:else if selectedId === 'Trigger'}
	<TriggersEditor
		on:applyArgs
		on:addPreprocessor={async (e) => {
			await insertNewPreprocessorModule(flowStore, flowStateStore, {
				language: 'bun'
			})
			stepsInputArgs.setStepArgs('preprocessor', e.detail.args ?? {})
			selectionManager.selectId('preprocessor')
		}}
		on:updateSchema={(e) => {
			const { payloadData, action } = e.detail
			$flowInputEditorState = { action, payloadData }
			selectionManager.selectId('Input')
		}}
		currentPath={$pathStore}
		initialPath={$initialPathStore}
		{fakeInitialPath}
		{noEditor}
		newItem={newFlow}
		isFlow={true}
		hasPreprocessor={!!flowStore.val.value.preprocessor_module}
		canHavePreprocessor={true}
		args={previewArgs.val}
		isDeployed={deployedPath ? !!deployedPath() : !!savedFlow && !newFlow && !savedFlow.draft_only}
		schema={flowStore.val.schema}
		{onDeployTrigger}
		chatMode={!!flowStore.val.value.chat_input_enabled}
		noList={!!testSession}
	/>
{:else if selectedId?.startsWith('subflow:')}
	<ExpandedSubflowStep
		{selectedId}
		onSubflowUpdated={() => flowModuleSchemaMap?.reloadExpandedSubflows()}
	/>
{:else}
	{@const dup = checkDup(flowStore.val.value.modules)}
	{#if dup}
		<div class="text-red-600 text-xl p-2">There are duplicate modules in the flow at id: {dup}</div>
	{:else}
		{#key selectedId}
			{#each flowStore.val.value.modules as flowModule, index (flowModule.id ?? index)}
				{@const slot = moduleSlot(() => flowStore.val.value.modules, flowModule.id, flowModule)}
				<FlowModuleWrapper
					{noEditor}
					bind:flowModule={slot.get, slot.set}
					previousModule={flowStore.val.value.modules[index - 1]}
					{enableAi}
					savedModule={savedModuleById(savedFlow?.value.modules, flowModule.id)}
					{forceTestTab}
					{highlightArg}
					{flowModuleSchemaMap}
				/>
			{/each}
		{/key}
	{/if}
{/if}
