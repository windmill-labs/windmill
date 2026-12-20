<script lang="ts">
	import { preventDefault, stopPropagation } from 'svelte/legacy'

	import Popover from '$lib/components/Popover.svelte'
	import DropdownV2 from '$lib/components/DropdownV2.svelte'
	import { classNames, type Item, type StateStore } from '$lib/utils'
	import {
		ArrowRight,
		EllipsisVertical,
		Pin,
		X,
		Play,
		Loader2,
		TriangleAlert,
		Maximize2
	} from 'lucide-svelte'
	import type { StepSettingView } from '../flowStepSettings'
	import { createEventDispatcher, getContext, tick, untrack } from 'svelte'
	import { sendUserToast } from '$lib/toast'
	import { fade } from 'svelte/transition'
	import type { FlowEditorContext } from '../types'
	import { twMerge } from 'tailwind-merge'
	import IdEditorInput from '$lib/components/IdEditorInput.svelte'
	import { dfs } from '../dfs'
	import { dfs as dfsPreviousResults } from '../previousResults'
	import { Drawer, Section } from '$lib/components/common'
	import DrawerContent from '$lib/components/common/drawer/DrawerContent.svelte'
	import { getDependeeAndDependentComponents } from '../flowExplorer'
	import { replaceId } from '../flowStore.svelte'
	import FlowModuleSchemaItemViewer from './FlowModuleSchemaItemViewer.svelte'
	import { recordedStepPreview, type ResultPreview } from '$lib/components/graph/flowEndpointLabel'
	import FlowResultPreview from '$lib/components/graph/FlowResultPreview.svelte'
	import StepAssets from '$lib/components/graph/StepAssets.svelte'
	import {
		assetDisplaysAsInputInFlowGraph,
		assetDisplaysAsOutputInFlowGraph,
		type AssetWithAltAccessType
	} from '$lib/components/assets/lib'
	import StepSettingsBar, { type RetryAttempts } from './StepSettingsBar.svelte'
	import {
		emitUiIntent,
		moduleIntentComponentId
	} from '$lib/components/copilot/chat/flow/uiIntents'
	import { findModuleInFlow } from '../flowTree'
	import type { PropPickerContext } from '$lib/components/prop_picker'
	import OutputPicker from '$lib/components/flows/propPicker/OutputPicker.svelte'
	import OutputPickerInner from '$lib/components/flows/propPicker/OutputPickerInner.svelte'
	import BrowseNodeButton from '$lib/components/flows/propPicker/BrowseNodeButton.svelte'
	import type { FlowState } from '$lib/components/flows/flowState'
	import { Button } from '$lib/components/common'
	import ModuleTest from '$lib/components/ModuleTest.svelte'
	import { getStepHistoryLoaderContext } from '$lib/components/stepHistoryLoader.svelte'
	import type { FlowModule, Job } from '$lib/gen'
	import {
		getNodeColorClasses,
		aiActionToNodeState,
		type FlowNodeState
	} from '$lib/components/graph'
	import type { ModuleActionInfo } from '$lib/components/flows/flowDiff'
	import DiffActionBar from './DiffActionBar.svelte'
	import { getGraphContext } from '$lib/components/graph/graphContext'
	import MoveHandleButton from '$lib/components/graph/MoveHandleButton.svelte'
	import { useRoleCapabilities } from '$lib/operatorWriteRights'
	import { getFlowTestSession } from '../testing/flowTestSession.svelte'
	import { getFlowRunStatusContext } from '$lib/components/graph/flowRunStatus.svelte'
	import { usedPinnedResult } from '../flowMock'

	const roleCaps = useRoleCapabilities()

	interface Props {
		selected?: boolean
		deletable?: boolean
		moduleAction: ModuleActionInfo | undefined
		/** Configured settings to badge, from flowStepSettings. */
		settings?: StepSettingView[]
		/** The resources and files the step's code reads or writes. */
		assets?: AssetWithAltAccessType[]
		mock?:
			| {
					enabled?: boolean
					return_value?: unknown
					preview_only?: boolean
			  }
			| undefined
		bold?: boolean
		id?: string | undefined
		label: string
		path?: string
		/** Page of the script or flow `path` names, linked from the label's tooltip. */
		pathHref?: string
		runModule?: FlowModule
		nodeState?: FlowNodeState
		retries?: number | undefined
		/** In a run, while its concurrency limit holds the step back. */
		held?: { since?: string; nextCheck?: Date | string }
		/** In a run, the attempts the retry badge picks from. */
		attempts?: RetryAttempts | undefined
		warningMessage?: string | undefined
		editMode?: boolean
		alwaysShowOutputPicker?: boolean
		loopStatus?: { type: 'inside' | 'self'; flow: 'forloopflow' | 'whileloopflow' } | undefined
		icon?: import('svelte').Snippet
		onTestUpTo?: ((id: string) => void) | undefined
		inputTransform?: Record<string, any> | undefined
		onUpdateMock?: (mock: {
			enabled: boolean
			return_value?: unknown
			preview_only?: boolean
		}) => void
		onEditInput?: (moduleId: string, key: string) => void
		flowJob?: Job | undefined
		isOwner?: boolean
		enableTestRun?: boolean
		maximizeSubflow?: () => void
		menuItems?: Item[]
	}

	let {
		selected = false,
		deletable = false,
		moduleAction = undefined,
		settings = [],
		assets = undefined,
		mock = { enabled: false },
		bold = false,
		id = undefined,
		label,
		path = '',
		pathHref = undefined,
		runModule,
		nodeState,
		retries = undefined,
		held = undefined,
		attempts = undefined,
		warningMessage = undefined,
		editMode = false,
		alwaysShowOutputPicker = false,
		loopStatus = undefined,
		icon,
		onTestUpTo,
		inputTransform,
		onUpdateMock,
		onEditInput,
		flowJob,
		enableTestRun = false,
		maximizeSubflow = undefined,
		menuItems = undefined
	}: Props = $props()

	const flowEditorContext = getContext<FlowEditorContext | undefined>('FlowEditorContext')
	const flowInputsStore = flowEditorContext?.flowInputsStore
	const flowStore = flowEditorContext?.flowStore

	const flowGraphContext = getGraphContext()
	const diffManager = flowGraphContext?.diffManager
	const moveManager = flowGraphContext?.moveManager

	// Hide per-node action buttons when multiple nodes are selected (multi-select mode)
	let isMultiSelected = $derived((flowGraphContext?.selectionManager?.selectedIds?.length ?? 0) > 1)

	let pickableIds: Record<string, any> | undefined = $state(undefined)

	const dispatch = createEventDispatcher()

	const propPickerContext = getContext<PropPickerContext>('PropPickerContext')
	const flowPropPickerConfig = propPickerContext?.flowPropPickerConfig
	const pickablePropertiesFiltered = propPickerContext?.pickablePropertiesFiltered

	$effect(() => {
		pickableIds = $pickablePropertiesFiltered?.priorIds
	})

	let editId = $state(false)

	let newId: string = $state(untrack(() => id) ?? '')

	let mod = $derived(
		id && flowStore?.val?.value ? dfsPreviousResults(id, flowStore.val, false)[0] : undefined
	)
	// Script and inline steps are tested as a script preview, which the server allows only to a
	// role with code and run, whatever its flows level.
	let builderCannotTestStep = $derived(
		(mod?.value.type === 'script' || mod?.value.type === 'rawscript') &&
			!($roleCaps.code && $roleCaps.run)
	)
	let moduleTest: ModuleTest | undefined = $state(undefined)
	let testIsLoading = $state(false)
	let hover = $state(false)
	let connectingData: any | undefined = $state(undefined)
	let outputPicker: OutputPicker | undefined = $state(undefined)
	let testJob: any | undefined = $state(undefined)
	let outputPickerBarOpen = $state(false)
	// Holds the In/Out bar open while the settings menu is, so the bar it sits above doesn't
	// jump back up, menu and all, when the pointer leaves the step for the menu.
	let settingsMenuOpen = $state(false)
	let dropdownOpen = $state(false)

	let flowStateStore = $derived(flowEditorContext?.flowStateStore)

	let stepHistoryLoader = getStepHistoryLoaderContext()

	function updateConnectingData(
		id: string | undefined,
		pickableIds: Record<string, any> | undefined,
		flowPropPickerConfig: any | undefined,
		flowStateStore: StateStore<FlowState> | undefined
	) {
		if (!id) return
		connectingData =
			flowPropPickerConfig && pickableIds && Object.keys(pickableIds).includes(id)
				? pickableIds[id]
				: (flowStateStore?.val?.[id]?.previewResult ?? {})
	}
	$effect(() => {
		updateConnectingData(id, pickableIds, $flowPropPickerConfig, flowStateStore)
	})

	let isConnectingCandidate = $derived(
		!!id && !!$flowPropPickerConfig && !!pickableIds && Object.keys(pickableIds).includes(id)
	)

	let isMoving = $derived(!!moveManager?.dragging || !!moveManager?.movingModuleId)

	const icon_render = $derived(icon)

	let testRunDropdownOpen = $state(false)

	let outputPickerInner: OutputPickerInner | undefined = $state(undefined)
	let historyOpen = $derived.by(() => outputPickerInner?.getHistoryOpen?.() ?? false)

	const session = getFlowTestSession()
	const flowRunStatus = getFlowRunStatusContext()
	// Only the editor's own graph: a run viewer mounted inside the editor keeps its own nodes.
	let testSession = $derived(editMode ? session : undefined)
	// The session's own run drawn read-only (opened from Run history, or on the flow's page) also
	// opens a step's result through the session, so the panel can mark the result a click opened.
	const runSession = $derived(
		testSession ??
			(session?.job && flowRunStatus?.flowJob?.id === session.job.id ? session : undefined)
	)

	// The test editor picks from the input's own list, so a step has no picker of its own there.
	const outputPickerVisible = $derived(
		editMode &&
			!testSession &&
			(isConnectingCandidate || alwaysShowOutputPicker) &&
			!!id &&
			!isMoving
	)
	// While an input there lists its sources, the graph shows which steps it can read: the others
	// fade, and a click on one it can read lists that step's result in the input's list.
	const browse = $derived(
		testSession && isConnectingCandidate ? $flowPropPickerConfig?.onBrowse : undefined
	)
	const outOfReach = $derived(
		!!testSession && !!$flowPropPickerConfig && !isConnectingCandidate && !selected
	)
	// Pointing at a step to read from it is not reaching for its actions.
	const actionsShown = $derived((hover && !browse) || selected || dropdownOpen)

	const diffState = $derived(aiActionToNodeState(moduleAction?.action))
	// Diff action colors take priority over execution state, except on a run's graph: a step changed
	// since the run keeps its status there, and the change is only its color.
	let effectiveState = $derived(
		flowGraphContext?.runView && nodeState ? nodeState : (diffState ?? nodeState)
	)
	const inlineStatus = $derived(
		flowGraphContext?.compactNodes &&
			(effectiveState === 'Success' ||
				effectiveState === 'Failure' ||
				effectiveState === 'InProgress')
	)
	// The node then reads "Pinned" where a duration would be, which stands in for the pin badge.
	const usedPin = $derived(
		!!flowGraphContext?.compactNodes &&
			effectiveState === 'Success' &&
			usedPinnedResult(mock, flowRunStatus?.getModuleState(id))
	)
	let colorClasses = $derived(
		getNodeColorClasses(diffState ?? (inlineStatus ? undefined : effectiveState), selected)
	)
	const notReached = $derived(
		flowGraphContext?.compactNodes &&
			!!id &&
			!effectiveState?.startsWith('_AI') &&
			!!flowRunStatus?.didNotRun(id)
	)

	// The graph holds one state per step, its newest test or run. A step edited since keeps that
	// result, faded, until it is tested again.
	const stale = $derived(!!testSession && !!mod && testSession.editedSinceResult(mod))
	const STALE_NOTE = 'Edited since this result. Test the step again for a new one.'

	function stepResult(compact?: boolean, shapeOnly?: boolean): ResultPreview | undefined {
		const step = runModule ?? mod
		if (!step || !id || effectiveState !== 'Success' || flowRunStatus?.keptSteps?.has(id)) return
		return recordedStepPreview(step, flowRunStatus?.getModuleState(id), compact, shapeOnly)
	}
	// Read when the node's tooltip opens, so an idle graph computes no preview.
	function resultPeek(): ResultPreview | undefined {
		if (!flowGraphContext?.showResultValues) return stepResult()
	}

	// Every step that returned something says what. By default a caption under the node gives the
	// result's shape and leaves the node's height, and so the layout, as it is. Show values puts the
	// values, which can be private, in the node instead.
	const showValues = $derived(!!flowGraphContext?.showResultValues)
	const runResult = $derived(
		flowGraphContext?.compactNodes
			? stepResult(flowGraphContext.wrapStepLabels, !showValues)
			: undefined
	)
	const preview = $derived(showValues ? runResult : undefined)
	const shape = $derived(showValues ? undefined : runResult)

	const twoRows = $derived(
		typeof preview === 'object' && preview.kind === 'object' && (preview.fields?.length ?? 0) > 2
	)
	// A node showing values grows past the box the layout gives it, by this much above and below.
	const overhang = $derived(twoRows ? 16 : preview ? 12 : 0)

	// The graph's Assets setting hides them, as it drops the room the layout keeps for them.
	const showAssets = flowGraphContext?.showAssets
	const readAssets = $derived(
		$showAssets === false ? [] : (assets ?? []).filter(assetDisplaysAsInputInFlowGraph)
	)
	const writtenAssets = $derived(
		$showAssets === false ? [] : (assets ?? []).filter(assetDisplaysAsOutputInFlowGraph)
	)
	const hasWarning = $derived(
		deletable &&
			!isMoving &&
			((!!id && Object.values($flowInputsStore?.[id]?.flowStepWarnings || {}).length > 0) ||
				Boolean(warningMessage))
	)

	// Loops and branches test from their panel's own choices, not as one step.
	let graphTestable = $derived(
		!!testSession &&
			!!mod &&
			!['forloopflow', 'whileloopflow', 'branchone', 'branchall'].includes(mod.value.type) &&
			!builderCannotTestStep
	)
	let graphTesting = $derived(
		!!id && (flowEditorContext?.modulesTestStates?.states[id]?.loading ?? false)
	)

	async function testFromGraph() {
		const step = id
		const selection = flowGraphContext?.selectionManager
		if (!testSession || !selection || !step || !$roleCaps.run || graphTesting) return
		selection.selectId(step, { openPanel: true })
		await tick()
		if (selection.getSelectedId() === step && !testSession.testOpenStep?.(step)) {
			sendUserToast(
				'Testing is unavailable in this view. Open the step to check its settings.',
				true
			)
		}
	}

	function openStepResult() {
		const selection = flowGraphContext?.selectionManager
		if (runSession && id && selection) runSession.openRunStep(id, selection)
	}
</script>

{#if deletable && id && editId}
	{@const flowStore = flowEditorContext?.flowStore ?? undefined}
	{@const getDeps = getDependeeAndDependentComponents(
		id,
		flowStore?.val?.value.modules ?? [],
		flowStore?.val?.value.failure_module
	)}
	<Drawer bind:open={editId}>
		<DrawerContent title="Rename step {id}" on:close={() => (editId = false)}>
			<div class="flex flex-col gap-8">
				<IdEditorInput
					buttonText="Rename"
					label="New step ID"
					initialId={id}
					acceptUnderScores
					reservedIds={dfs(flowStore?.val?.value.modules ?? [], (x) => x.id)}
					bind:value={newId}
					onSave={({ oldId, newId }) => {
						dispatch('changeId', { id: oldId, newId, deps: getDeps?.dependents ?? {} })
						editId = false
					}}
					onClose={() => {
						editId = false
					}}
				/>
				<Section
					label="Expressions to rewrite"
					description="Every expression that reads this step's result is updated to the new ID: step inputs, skip and stop conditions, and loop and branch settings."
				>
					{#if Object.keys(getDeps?.dependents ?? {}).length > 0}
						<div class="flex flex-col gap-4">
							{#each Object.entries(getDeps?.dependents ?? {}) as [stepId, exprs] (stepId)}
								<div class="flex flex-col gap-1">
									<div class="text-xs font-semibold text-emphasis">
										Step <span class="font-mono">{stepId}</span>
									</div>
									{#each exprs as expr}
										<div
											class="flex flex-wrap items-center gap-x-2 gap-y-0.5 rounded-md bg-surface-secondary px-2 py-1.5 text-2xs font-mono"
										>
											<span class="text-secondary line-through break-all">{expr}</span>
											<ArrowRight size={12} class="shrink-0 text-secondary" />
											<span class="text-emphasis break-all">{replaceId(expr, id, newId)}</span>
										</div>
									{/each}
								</div>
							{/each}
						</div>
					{:else}
						<div class="text-2xs text-hint">No other step reads this step's result.</div>
					{/if}
				</Section>
			</div>
		</DrawerContent>
	</Drawer>
{/if}

<!-- With a test session this is the step's only test instance, whose unmount ends the test it
runs: it must not follow the In/Out bar, which a move or the end of a connection hides. -->
{#if deletable && id && flowStore && (testSession || outputPickerVisible)}
	{#if mod && flowStateStore?.val?.[id]}
		<ModuleTest
			bind:this={moduleTest}
			{mod}
			bind:testIsLoading
			bind:testJob
			onJobDone={() => {
				outputPickerInner?.setJobPreview?.()
			}}
		/>
	{/if}
{/if}

<div class="relative" class:flex={!!preview}>
	<!-- svelte-ignore a11y_click_events_have_key_events -->
	<!-- svelte-ignore a11y_no_static_element_interactions -->
	<div
		class={classNames(
			'relative w-full module flex rounded-md cursor-pointer max-w-full',
			twoRows ? '-my-4' : preview && '-my-3',
			flowGraphContext?.compactNodes
				? 'ring-1 ring-border-light hover:ring-border'
				: 'drop-shadow-sm',
			notReached && !selected
				? 'border border-dashed bg-surface-secondary ring-0'
				: colorClasses.bg,
			outOfReach ? 'opacity-40' : undefined
		)}
		style="width: 275px; height: {twoRows ? 66 : preview ? 58 : 34}px;"
		onmouseenter={() => (hover = true)}
		onmouseleave={() => (hover = false)}
		onpointerdown={stopPropagation(preventDefault((e) => dispatch('pointerdown', e)))}
	>
		{#if id}
			<DiffActionBar moduleId={id} {moduleAction} {diffManager} />
		{/if}
		{#if browse && id}
			<BrowseNodeButton
				path="results.{id}"
				title="Show what this step returns in the list"
				onBrowse={browse}
			/>
		{/if}
		<div
			class={classNames('absolute inset-0 z-0 rounded-md outline-offset-0', colorClasses.outline)}
		></div>
		<div
			class="absolute text-sm {editMode
				? 'right-2'
				: 'right-0'} flex flex-row items-start gap-1 z-10 transition-all duration-100"
			style={editMode
				? `bottom: ${outputPickerBarOpen ? '-44px' : '-12px'}`
				: `top: calc(100% + ${outputPickerBarOpen ? '25px' : '3px'})`}
		>
			{#if settings.length > 0}
				<StepSettingsBar
					{settings}
					{retries}
					{held}
					{attempts}
					onOpenChange={(o) => (settingsMenuOpen = o)}
					onOpenSetting={editMode && id
						? (key) => {
								flowGraphContext?.selectionManager?.selectId(id, { openPanel: true })
								// Kept by the store until the step's panel mounts and reads it.
								const mod = flowStore?.val ? findModuleInFlow(flowStore.val.value, id) : null
								emitUiIntent({
									kind: 'open_module_tab',
									componentId: moduleIntentComponentId(mod?.value.type, id),
									tab: key
								})
							}
						: undefined}
				/>
			{/if}
			{#if mock?.enabled && !usedPin}
				<Popover notClickable>
					<button
						transition:fade|local={{ duration: 200 }}
						aria-label={mock.preview_only ? 'Pinned in test runs' : 'Pinned in every run'}
						class="center-center h-5 px-1 rounded-md border bg-surface text-secondary"
						onclick={() => {
							if (testSession) openStepResult()
							else outputPicker?.toggleOpen()
						}}
						data-popover
					>
						<Pin size={12} />
					</button>
					{#snippet text()}
						{mock.preview_only ? 'Pinned in test runs' : 'Pinned in every run'}
					{/snippet}
				</Popover>
			{/if}
		</div>
		<div class="flex min-w-0 flex-col w-full">
			<FlowModuleSchemaItemViewer
				orderHint={mod?.value.type === 'branchall'
					? mod.value.parallel
						? 'In parallel'
						: 'In order'
					: undefined}
				pinned={usedPin}
				nodeState={effectiveState}
				{label}
				{path}
				{pathHref}
				{id}
				{bold}
				bind:editId
				disableEditId={isMultiSelected}
				{colorClasses}
				note={stale ? STALE_NOTE : undefined}
			>
				{#snippet icon()}
					{@render icon_render?.()}
				{/snippet}
				{#snippet peek()}
					{@const result = resultPeek()}
					{#if result}
						<div class="mt-1.5 flex max-w-72 min-w-0 text-2xs">
							<FlowResultPreview preview={result} />
						</div>
					{/if}
				{/snippet}
			</FlowModuleSchemaItemViewer>
			{#if preview}
				<!-- Indented under the step's name, past its status icon. -->
				<span class={['flex min-h-5 min-w-0 items-center pb-1.5 pl-8 pr-2', stale && 'opacity-50']}>
					<FlowResultPreview {preview} />
				</span>
			{/if}

			{#if outputPickerVisible && !isMultiSelected}
				<OutputPicker
					bind:this={outputPicker}
					{selected}
					hover={hover || settingsMenuOpen}
					{isConnectingCandidate}
					{historyOpen}
					{inputTransform}
					id={id ?? ''}
					bind:bottomBarOpen={outputPickerBarOpen}
					{loopStatus}
					{onEditInput}
				>
					{#snippet children({ allowCopy, isConnecting, selectConnection })}
						<OutputPickerInner
							{allowCopy}
							prefix={'results'}
							connectingData={isConnecting ? connectingData : undefined}
							{mock}
							{testJob}
							moduleId={id}
							onSelect={selectConnection}
							{onUpdateMock}
							{path}
							{loopStatus}
							logsToggle
							rightMargin
							historyOffset={{ mainAxis: 12, crossAxis: -9 }}
							clazz="p-1"
							isLoading={testIsLoading ||
								(id ? stepHistoryLoader?.stepStates[id]?.loadingJobs : false)}
							initial={id ? stepHistoryLoader?.stepStates[id]?.initial : undefined}
							bind:this={outputPickerInner}
						/>
					{/snippet}
				</OutputPicker>
			{/if}
		</div>

		{#if deletable && !isMoving}
			{#if maximizeSubflow !== undefined}
				{@render buttonMaximizeSubflow?.()}
			{/if}
			{#if (id && Object.values($flowInputsStore?.[id]?.flowStepWarnings || {}).length > 0) || Boolean(warningMessage)}
				<Popover
					style="will-change: transform;"
					class={twMerge(
						'absolute -translate-y-[100%] top-1 -left-1',
						'flex items-center justify-center rounded-b-none rounded-md p-1 shadow-md  duration-0 ',
						id &&
							Object.values($flowInputsStore?.[id]?.flowStepWarnings || {})?.some(
								(x) => x.type === 'error'
							)
							? 'border-red-600 text-red-600 bg-red-100 hover:bg-red-300'
							: ' text-yellow-600 bg-yellow-100 hover:bg-yellow-300'
					)}
				>
					{#snippet text()}
						<ul class="list-disc px-2">
							{#if id}
								{#each Object.values($flowInputsStore?.[id]?.flowStepWarnings || {}) as m}
									<li>
										{m.message}
									</li>
								{/each}
							{/if}
						</ul>
					{/snippet}

					<TriangleAlert size={12} strokeWidth={2} />
				</Popover>
			{/if}

			{#if !isMultiSelected && testSession && mod && id}
				<!-- svelte-ignore a11y_no_static_element_interactions -->
				<div
					data-step-graph-actions
					class={twMerge(
						'absolute -translate-y-full top-0 h-7 p-1 flex flex-row items-center gap-1 focus-within:opacity-100 has-[[aria-expanded=true]]:opacity-100',
						!actionsShown && 'opacity-0',
						maximizeSubflow !== undefined ? 'right-[4.5rem]' : 'right-12'
					)}
					style="will-change: transform;"
					onpointerdown={(e) => e.stopPropagation()}
				>
					{#if graphTestable && !graphTesting}
						<Button
							variant="subtle"
							unifiedSize="2xs"
							iconOnly
							startIcon={{ icon: Play }}
							wrapperClasses="bg-surface-tertiary rounded-md"
							btnClasses="nokey text-secondary focus-visible:ring-2 focus-visible:ring-blue-300"
							disabled={!$roleCaps.run}
							title={$roleCaps.run ? 'Test step' : 'Your role cannot run steps in this workspace'}
							aria-label="Test step"
							onClick={testFromGraph}
						/>
					{/if}
				</div>
			{/if}

			{#if !isMultiSelected && id !== 'preprocessor' && moveManager && id}
				<div
					class="absolute -translate-y-full top-0 right-6 h-7 p-1 min-w-7"
					style="will-change: transform;"
				>
					<MoveHandleButton
						{moveManager}
						moduleId={id}
						singleNode
						visible={actionsShown}
						onClickMove={() => dispatch('move')}
						class="trash group-hover:block"
					/>
				</div>
			{/if}

			{#if !isMultiSelected && menuItems && menuItems.length > 0}
				<!-- svelte-ignore a11y_no_static_element_interactions -->
				<div
					data-step-actions
					class="absolute -translate-y-full top-0 -right-2 h-7 p-1 min-w-7"
					style="will-change: transform;"
					onpointerdown={(e) => e.stopPropagation()}
				>
					<DropdownV2
						items={menuItems}
						triggerLabel={`Actions for ${label || id}`}
						class={twMerge(
							'nokey p-1 text-secondary bg-surface hover:bg-surface-tertiary shadow-md rounded-md focus-visible:ring-2 focus-visible:ring-blue-300',
							!actionsShown && 'opacity-0 focus-visible:opacity-100'
						)}
						placement="bottom-end"
						bind:open={dropdownOpen}
						fixedHeight={false}
						usePointerDownOutside
					>
						{#snippet buttonReplacement()}
							<EllipsisVertical size={12} />
						{/snippet}
					</DropdownV2>
				</div>
			{/if}
		{:else if maximizeSubflow !== undefined}
			{@render buttonMaximizeSubflow?.()}
		{/if}
	</div>

	<!-- Captions sit in the gaps between steps and keep the canvas colour, gaps between them included,
	     which masks the edge that leaves or enters the node at its middle and the edges that sweep
	     sideways into a branch join right under a step. Their widths stop short of the step's
	     actions above it and of its settings badges below it. -->
	{#if readAssets.length}
		<!-- svelte-ignore a11y_no_static_element_interactions -->
		<div
			class={[
				'nodrag nopan absolute flex min-w-0 items-center gap-1 rounded-sm bg-surface-secondary',
				hasWarning ? 'left-6 max-w-[calc(100%-6.75rem)]' : 'left-1 max-w-[calc(100%-5.5rem)]'
			]}
			style:bottom="calc(100% + {2 + overhang}px)"
			onpointerdown={stopPropagation((e) => dispatch('pointerdown', e))}
		>
			<StepAssets assets={readAssets} access="r" />
		</div>
	{/if}
	{#if shape || writtenAssets.length}
		<!-- svelte-ignore a11y_no_static_element_interactions -->
		<div
			class="nodrag nopan absolute left-1 flex max-w-[calc(100%-4rem)] min-w-0 items-center gap-1 rounded-sm bg-surface-secondary"
			style:top="calc(100% + {2 + overhang}px)"
			onpointerdown={stopPropagation((e) => dispatch('pointerdown', e))}
		>
			{#if shape}
				<!-- A click opens the step on this result. -->
				<button
					type="button"
					class="flex max-w-[8rem] min-w-0 shrink-0 rounded-sm bg-surface-secondary px-1 hover:underline focus-visible:ring-2 focus-visible:ring-blue-300"
					title={stale ? STALE_NOTE : undefined}
					onpointerdown={stopPropagation((e) => {
						if (!runSession) dispatch('pointerdown', e)
					})}
					onclick={openStepResult}
				>
					<!-- Faded inside the button, which stays opaque to mask the edges. -->
					<span class={['flex min-w-0', stale && 'opacity-50']}>
						<FlowResultPreview preview={shape} label={false} />
					</span>
				</button>
			{/if}
			<StepAssets assets={writtenAssets} access="w" max={shape ? 1 : 2} />
		</div>
	{/if}

	{#if editMode && enableTestRun && flowJob?.type !== 'QueuedJob' && !isMoving && !testSession}
		<!-- svelte-ignore a11y_no_static_element_interactions -->
		<div
			class="absolute top-1/2 -translate-y-1/2 -translate-x-[100%] -left-[0] flex items-center w-fit px-1 h-9 min-w-9"
			onmouseenter={() => (hover = true)}
			onmouseleave={() => (hover = false)}
		>
			{#if !isMultiSelected && (hover || selected || testRunDropdownOpen) && outputPickerVisible && !builderCannotTestStep}
				<div class="bg-surface rounded-md" transition:fade={{ duration: 100 }} data-run-button={id}>
					{#if !testIsLoading}
						<Button
							size="xs"
							title="Run"
							variant="default"
							btnClasses="px-1 py-1.5 bg-surface"
							on:click={() => {
								outputPicker?.toggleOpen(true)
								moduleTest?.runTestWithStepArgs()
							}}
							dropdownItems={[
								{
									label: 'Test up to here',
									onClick: () => {
										if (id) {
											onTestUpTo?.(id)
										}
									}
								}
							]}
							dropdownBtnClasses="!w-3 px-0.5"
							bind:dropdownOpen={testRunDropdownOpen}
						>
							{#if testIsLoading}
								<Loader2 size={12} class="animate-spin" />
							{:else}
								<Play size={12} />
							{/if}
						</Button>
					{:else}
						<Button
							size="xs"
							color="red"
							variant="contained"
							btnClasses="!h-[25.5px] !w-[36px] !p-1.5 gap-0.5"
							on:click={async () => {
								moduleTest?.cancelJob()
							}}
						>
							<Loader2 size={10} class="animate-spin mr-0.5" />
							<X size={14} />
						</Button>
					{/if}
				</div>
			{/if}
		</div>
	{/if}
</div>

{#snippet buttonMaximizeSubflow()}
	<div class="absolute -translate-y-[100%] top-2 right-12 h-7 p-1">
		<button
			title="Expand subflow"
			class={twMerge(
				'center-center text-secondary shadow-sm bg-surface duration-0 hover:bg-surface-tertiary p-1',
				'shadow-md rounded-md',
				!isMultiSelected && (hover || selected) ? 'opacity-100' : 'opacity-50'
			)}
			onclick={(e) => {
				e.stopPropagation()
				e.preventDefault()
				maximizeSubflow?.()
			}}
			onpointerdown={(e) => {
				e.stopPropagation()
				e.preventDefault()
			}}
		>
			<Maximize2 size={12} />
		</button>
	</div>
{/snippet}
