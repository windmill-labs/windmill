<script lang="ts">
	import { getContext } from 'svelte'
	import { fade } from 'svelte/transition'
	import { Database, Square } from 'lucide-svelte'
	import NodeWrapper from './NodeWrapper.svelte'
	import FlowStartNode from './FlowStartNode.svelte'
	import type { InputN } from '../../graphBuilder.svelte'
	import InsertModulePopover from '$lib/components/flows/map/InsertModulePopover.svelte'
	import InsertModuleButton from '$lib/components/flows/map/InsertModuleButton.svelte'
	import DiffActionBar from '$lib/components/flows/map/DiffActionBar.svelte'
	import FlowGraphPreviewButton from '$lib/components/flows/map/FlowGraphPreviewButton.svelte'
	import OutputPicker from '$lib/components/flows/propPicker/OutputPicker.svelte'
	import OutputPickerInner from '$lib/components/flows/propPicker/OutputPickerInner.svelte'
	import BrowseNodeButton from '$lib/components/flows/propPicker/BrowseNodeButton.svelte'
	import type { PropPickerContext } from '$lib/components/prop_picker'
	import Popover from '$lib/components/Popover.svelte'
	import { schemaToObject } from '$lib/schema'
	import type { Schema } from '$lib/common'
	import type { FlowEditorContext } from '$lib/components/flows/types'
	import { getFlowTestSession } from '$lib/components/flows/testing/flowTestSession.svelte'
	import { runInputNames, schemaInputNames } from '../../flowEndpointLabel'
	import { getGraphContext } from '../../graphContext'
	import { getFlowRunStatusContext } from '../../flowRunStatus.svelte'
	import FunnelCog from '$lib/components/icons/FunnelCog.svelte'
	import StepAssets from '../../StepAssets.svelte'

	interface Props {
		data: InputN['data']
	}

	let { data }: Props = $props()

	const graph = getGraphContext()
	const { selectionManager, diffManager, showAssets } = graph
	const flowRunStatus = getFlowRunStatusContext()
	// The resources and files a run was given as inputs.
	const inputAssets = $derived($showAssets === false ? [] : (data.assets ?? []))

	const flowEditorContext = getContext<FlowEditorContext | undefined>('FlowEditorContext')
	const { previewArgs, flowStore } = flowEditorContext || {}
	const session = getFlowTestSession()
	// Only the editor's own graph: a run viewer mounted inside the editor keeps its own nodes.
	const inTestSession = $derived(!!session && data.editMode)
	const flowPropPickerConfig = getContext<PropPickerContext | undefined>(
		'PropPickerContext'
	)?.flowPropPickerConfig
	// Every step can read the flow inputs.
	const browse = $derived(inTestSession ? $flowPropPickerConfig?.onBrowse : undefined)

	let topFlowInput = $derived(
		flowStore?.val && previewArgs && flowStore?.val?.schema
			? schemaToObject(flowStore?.val.schema as Schema, previewArgs.val || {})
			: undefined
	)

	const inputs = $derived(
		data.editMode && flowStore
			? schemaInputNames(flowStore.val.schema as Schema | undefined)
			: flowRunStatus?.flowJob
				? runInputNames(flowRunStatus.flowJob)
				: data.inputNames
	)

	const selected = $derived(!!selectionManager?.isNodeSelected('Input'))
	const multiSelected = $derived((selectionManager?.selectedIds?.length ?? 0) > 1)
	let hover = $state(false)
	let hoverPreview = $state(false)

	// A preprocessor turns what a trigger sends into the inputs, so it is offered beside the
	// triggers, once the flow has steps.
	const canAddPreprocessor = $derived(
		data.insertable &&
			data.showTriggers &&
			!data.hasPreprocessor &&
			!flowEditorContext?.start?.welcome()
	)
</script>

<DiffActionBar
	moduleId="Input"
	moduleAction={data.moduleAction}
	{diffManager}
	flowStore={flowEditorContext?.flowStore}
/>

<NodeWrapper wrapperClass="group/input">
	{#snippet children()}
		{#if canAddPreprocessor}
			<div
				class="absolute bottom-full left-0 right-0 center-center pb-8 opacity-0 transition-opacity group-hover/input:opacity-100 group-focus-within/input:opacity-100 [@media(hover:none)]:opacity-100"
			>
				<InsertModulePopover
					disableAi={data.disableAi}
					allowTrigger
					kind="preprocessor"
					on:new={(e) => {
						data?.eventHandlers.insert({
							index: 0,
							kind: e.detail.kind,
							inlineScript: e.detail.inlineScript,
							isPreprocessor: true
						})
					}}
					on:pickScript={(e) => {
						data?.eventHandlers.insert({
							index: 0,
							kind: e.detail.kind,
							script: e.detail,
							isPreprocessor: true
						})
					}}
				>
					{#snippet trigger()}
						<InsertModuleButton
							title="Transform what triggers send before the first step"
							id="flow-editor-add-preprocessor"
							Icon={FunnelCog}
						/>
					{/snippet}
				</InsertModulePopover>
			</div>
		{/if}
		<!-- svelte-ignore a11y_no_static_element_interactions -->
		<div
			class="relative flex flex-col"
			onmouseenter={() => (hover = true)}
			onmouseleave={() => (hover = false)}
		>
			<FlowStartNode
				eventHandlers={data.eventHandlers}
				editMode={data.editMode}
				newFlow={data.newFlow}
				disableAi={data.disableAi}
				showTriggers={data.showTriggers}
				chat={data.chatInputEnabled}
				{inputs}
			/>
			{#if browse}
				<BrowseNodeButton
					path="flow_input"
					title="Show the flow inputs in the list"
					onBrowse={browse}
				/>
			{/if}
			{#if inputAssets.length}
				<div
					class="nodrag nopan absolute bottom-full left-1 mb-0.5 flex max-w-[calc(100%-5.5rem)] min-w-0 items-center gap-1"
				>
					<StepAssets assets={inputAssets} access="r" />
				</div>
			{/if}
			<!-- The test editor picks from the input's own list, so the node has no picker there. -->
			{#if data.editMode && !multiSelected && !inTestSession}
				<OutputPicker {selected} {hover} id="Input" isConnectingCandidate variant="virtual">
					{#snippet children({ allowCopy, isConnecting, selectConnection })}
						<OutputPickerInner
							{allowCopy}
							prefix="flow_input"
							connectingData={isConnecting ? topFlowInput : undefined}
							onSelect={selectConnection}
							moduleId=""
							hideHeaderBar
							simpleViewer={topFlowInput}
							rightMargin
							historyOffset={{ mainAxis: 12, crossAxis: -9 }}
							clazz="p-1"
							onEditInput={data.eventHandlers.editInput}
							selectionId="Input"
							testJob={flowRunStatus?.flowJob}
							disableMock
							disableHistory
						/>
					{/snippet}
				</OutputPicker>
			{/if}
			<div class="absolute text-sm right-12 -bottom-3 flex flex-row gap-1 z-10">
				{#if data.cache}
					<Popover notClickable>
						<div
							transition:fade|local={{ duration: 200 }}
							class="center-center rounded border bg-surface border-gray-400 text-secondary px-1 py-0.5"
						>
							<Database size={12} />
						</div>
						{#snippet text()}
							Cached
						{/snippet}
					</Popover>
				{/if}
				{#if data.earlyStop}
					<Popover notClickable>
						<div
							transition:fade|local={{ duration: 200 }}
							class="center-center bg-surface rounded border border-gray-400 text-secondary px-1 py-0.5"
						>
							<Square size={12} />
						</div>
						{#snippet text()}
							Early stop if condition met
						{/snippet}
					</Popover>
				{/if}
			</div>
			{#if data.editMode && !inTestSession && !multiSelected}
				<!-- svelte-ignore a11y_no_static_element_interactions -->
				<div
					class="absolute bottom-0 -translate-x-[100%] -left-[0] flex justify-end w-fit px-2 min-w-32"
					onmouseenter={() => (hoverPreview = true)}
					onmouseleave={() => (hoverPreview = false)}
				>
					<FlowGraphPreviewButton
						isRunning={data.isRunning}
						hover={hoverPreview}
						{selected}
						onTestFlow={() => data.eventHandlers.testFlow()}
						onCancelTestFlow={() => data.eventHandlers.cancelTestFlow()}
						onOpenPreview={() => data.eventHandlers.openPreview()}
						onHideJobStatus={() => data.eventHandlers.hideJobStatus()}
						individualStepTests={data.individualStepTests}
						job={flowRunStatus?.flowJob}
						showJobStatus={data.showJobStatus}
						flowHasChanged={data.flowHasChanged}
					/>
				</div>
			{/if}
		</div>
	{/snippet}
</NodeWrapper>
