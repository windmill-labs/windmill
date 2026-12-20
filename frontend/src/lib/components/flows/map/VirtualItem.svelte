<script lang="ts">
	import { Badge, Button } from '$lib/components/common'

	import FlowResultPreview from '../../graph/FlowResultPreview.svelte'
	import type { ResultPreview } from '../../graph/flowEndpointLabel'
	import VirtualItemWrapper from './VirtualItemWrapper.svelte'
	import OutputPicker from '$lib/components/flows/propPicker/OutputPicker.svelte'
	import OutputPickerInner from '$lib/components/flows/propPicker/OutputPickerInner.svelte'
	import BrowseNodeButton from '$lib/components/flows/propPicker/BrowseNodeButton.svelte'
	import type { PropPickerContext } from '$lib/components/prop_picker'
	import { getContext, type Snippet } from 'svelte'
	import Popover from '$lib/components/Popover.svelte'
	import { fade } from 'svelte/transition'
	import { Workflow, Check, Database, FileText, Square } from 'lucide-svelte'
	import FlowGraphPreviewButton from './FlowGraphPreviewButton.svelte'
	import type { Job } from '$lib/gen'
	import {
		NODE,
		getNodeColorClasses,
		aiActionToNodeState,
		type FlowNodeState
	} from '$lib/components/graph'
	import { getGraphContext } from '$lib/components/graph/graphContext'
	import { getFlowTestSession } from '../testing/flowTestSession.svelte'

	interface Props {
		label?: string | undefined
		selected: boolean
		selectable: boolean
		id?: string | undefined
		center?: boolean
		hideId?: boolean
		preLabel?: string | undefined
		inputJson?: Object | undefined
		prefix?: string
		cache?: boolean
		earlyStop?: boolean
		editMode?: boolean
		action?: 'added' | 'removed' | 'modified' | 'shadowed' | undefined
		icon?: import('svelte').Snippet
		onUpdateMock?: (mock: {
			enabled: boolean
			return_value?: unknown
			preview_only?: boolean
		}) => void
		onEditInput?: (moduleId: string, key: string) => void
		onTestFlow?: () => void
		isRunning?: boolean
		onCancelTestFlow?: () => void
		onOpenPreview?: () => void
		onHideJobStatus?: () => void
		individualStepTests?: boolean
		nodeKind?: 'input' | 'result'
		job?: Job
		showJobStatus?: boolean
		flowHasChanged?: boolean
		/** When set, overrides the node outline with this run-state's colored outline.
		 * Used to mark the branch taken at runtime on branchone/branchall nodes. */
		borderState?: FlowNodeState
		/** Draws the item as a label on the connector, a button that calls `onInspect`. */
		connector?: boolean
		outputPreview?: ResultPreview
		detail?: string
		/** Marks a connector label as the path the run on screen took. */
		taken?: boolean
		/** The connector label is a raw expression rather than a name. */
		labelIsCode?: boolean
		onInspect?: () => void
		/** Drawn right after a connector label, which stays centred on its edge. */
		trailing?: Snippet
	}

	let {
		label = undefined,
		selected,
		selectable,
		id = undefined,
		center = true,
		hideId = false,
		preLabel = undefined,
		inputJson = undefined,
		prefix = '',
		nodeKind,
		cache = false,
		earlyStop = false,
		editMode = false,
		action = undefined,
		icon,
		onUpdateMock,
		onEditInput,
		onTestFlow,
		isRunning,
		onCancelTestFlow,
		onOpenPreview,
		onHideJobStatus,
		individualStepTests = false,
		job,
		showJobStatus = false,
		flowHasChanged = false,
		borderState = undefined,
		connector = false,
		detail = undefined,
		outputPreview,
		taken = false,
		labelIsCode = false,
		onInspect,
		trailing
	}: Props = $props()

	const flowGraphContext = getGraphContext()
	const compact = $derived(!!flowGraphContext?.compactNodes && !preLabel)

	const session = getFlowTestSession()
	// Only the editor's own graph: a run viewer mounted inside the editor keeps its own nodes.
	let inTestSession = $derived(!!session && editMode)

	let isMultiSelected = $derived((flowGraphContext?.selectionManager?.selectedIds?.length ?? 0) > 1)

	const outputPickerVisible = $derived(
		(nodeKind || (inputJson && Object.keys(inputJson).length > 0)) && editMode
	)
	const flowPropPickerConfig = getContext<PropPickerContext | undefined>(
		'PropPickerContext'
	)?.flowPropPickerConfig
	// A loop's item holds the iteration (`iter`, or `iter_parent` a level down) for a step inside
	// the loop, and nothing for the others.
	const browsePath = $derived.by(() => {
		const key = !nodeKind && inputJson ? Object.keys(inputJson)[0] : undefined
		return key ? `${prefix}.${key}` : undefined
	})
	const browse = $derived(inTestSession ? $flowPropPickerConfig?.onBrowse : undefined)

	let hoverButton = $state(false)

	const outputType = $derived(
		showJobStatus &&
			!(
				inTestSession &&
				(nodeKind === 'input' ||
					session?.editedSteps?.changed.size ||
					session?.editedSteps?.added.size)
			)
			? job?.type === 'QueuedJob'
				? 'InProgress'
				: job?.type === 'CompletedJob'
					? job.success
						? 'Success'
						: 'Failure'
					: undefined
			: undefined
	)
	// Diff action colors take priority over execution state, fallback to _VirtualItem
	const effectiveState = $derived(aiActionToNodeState(action) ?? outputType ?? '_VirtualItem')
	let colorClasses = $derived(getNodeColorClasses(effectiveState, selected))
	// The branch taken at runtime keeps its outline regardless of selection so it stays visible.
	let outlineClasses = $derived(
		borderState ? getNodeColorClasses(borderState, true).outline : colorClasses.outline
	)
	const endpoint = $derived(compact && selectable && nodeKind && !action)
	const quiet = $derived(
		compact && !nodeKind && effectiveState === '_VirtualItem' && !selected && !borderState
	)
</script>

{#if connector}
	<div
		class="flex items-center justify-center px-2"
		style="width: {NODE.width}px; max-width: 100%; height: {NODE.height}px;"
	>
		<div class="relative flex min-w-0 max-w-full">
			<Button
				variant="subtle"
				unifiedSize="sm"
				{selected}
				title={detail ? `${label}: ${detail}` : label}
				wrapperClasses="min-w-0 max-w-full"
				btnClasses="h-auto min-h-6 max-w-full flex-col gap-0 py-0.5 px-2 leading-4 {taken
					? 'text-emphasis font-medium'
					: 'text-secondary font-normal'}"
				onpointerdown={() => onInspect?.()}
				onClick={(e) => {
					// The graph selects on pointerdown, and a select made later in the same click is
					// overridden; only a keyboard press reaches here with no pointerdown before it.
					if (e instanceof MouseEvent && e.detail > 0) return
					onInspect?.()
				}}
			>
				<span class="flex min-w-0 max-w-full items-center gap-1">
					{#if taken}
						<Check
							size={12}
							class="shrink-0 text-green-600 dark:text-green-400"
							aria-hidden="true"
						/>
						<span class="sr-only">Taken in this run:</span>
					{/if}
					<span class="truncate {labelIsCode ? 'font-mono text-2xs' : ''}">{label}</span>
				</span>
				{#if detail}
					<span class="max-w-full truncate text-2xs font-normal text-secondary">{detail}</span>
				{/if}
			</Button>
			{#if trailing}
				<div class="absolute left-full top-1/2 ml-1 -translate-y-1/2">{@render trailing()}</div>
			{/if}
		</div>
	</div>
{:else}
	<VirtualItemWrapper
		{label}
		selectable={selectable && !endpoint}
		{id}
		outputPickerVisible={outputPickerVisible ?? false}
		{colorClasses}
		{compact}
		quiet={quiet || !!endpoint}
		on:select
	>
		{#snippet children({ hover, select })}
			<div class="flex flex-col w-full">
				{#if endpoint}
					<div
						class="m-auto flex min-w-0 max-w-full items-center rounded-md border bg-surface-tertiary"
					>
						{@render icon?.()}
						<Button
							unifiedSize={outputPreview ? 'lg' : 'sm'}
							variant="subtle"
							{selected}
							startIcon={{
								icon: nodeKind === 'result' ? Workflow : FileText,
								classes: 'text-secondary'
							}}
							wrapperClasses="min-w-0 max-w-full shrink"
							classes="min-w-0"
							title={nodeKind === 'result' ? 'View flow result' : 'View flow inputs'}
							aria-label={outputPreview ? undefined : label}
							onClick={select}
						>
							{#if outputPreview}
								<FlowResultPreview preview={outputPreview} scope="flow" />
							{:else}
								<span class="truncate">{label}</span>
							{/if}
						</Button>
					</div>
				{:else}
					<div
						class="flex flex-row justify-between {outlineClasses} {center
							? 'items-center'
							: 'items-baseline'} overflow-hidden rounded-md text-2xs module text-primary {compact
							? `m-auto w-fit min-w-32 max-w-full min-h-7 px-3 gap-2 ${quiet ? 'hover:bg-surface-hover' : colorClasses.bg}`
							: 'w-full p-2'}"
					>
						{#if icon}
							{@render icon?.()}
						{/if}
						<div class="flex flex-col flex-grow max-w-full min-w-0" class:shrink-0={!compact}>
							{#if label}
								<div
									class="text-xs text-center {quiet ? 'text-secondary' : colorClasses.text} {compact
										? 'line-clamp-2 break-words'
										: 'truncate'}"
								>
									{label}
								</div>
							{/if}
							{#if preLabel}
								<div class="truncate text-2xs text-center"><pre>{preLabel}</pre></div>
							{/if}
						</div>
						{#if id && !hideId && !id?.startsWith('subflow:')}
							<div
								class="flex items-center min-w-0"
								class:shrink-0={compact}
								class:max-w-16={compact}
							>
								<Badge color="indigo" wrapperClass="w-full" baseClass="max-w-full" title={id}>
									<span class="max-w-full text-2xs truncate">{id}</span>
								</Badge>
							</div>
						{/if}
					</div>
				{/if}
				{#if browse && browsePath}
					<BrowseNodeButton
						path={browsePath}
						title="Show the loop's current item in the list"
						onBrowse={browse}
					/>
				{/if}
				<!-- The test editor picks from the input's own list, so the item has no picker there. -->
				{#if outputPickerVisible && !isMultiSelected && !inTestSession}
					<OutputPicker
						{selected}
						{hover}
						id={id ?? ''}
						isConnectingCandidate={nodeKind !== 'result'}
						variant="virtual"
					>
						{#snippet children({ allowCopy, isConnecting, selectConnection })}
							<OutputPickerInner
								{allowCopy}
								{prefix}
								connectingData={isConnecting ? inputJson : undefined}
								onSelect={selectConnection}
								moduleId={''}
								{onUpdateMock}
								hideHeaderBar={nodeKind !== 'result'}
								simpleViewer={inputJson}
								rightMargin
								historyOffset={{ mainAxis: 12, crossAxis: -9 }}
								clazz="p-1"
								{onEditInput}
								selectionId={id ?? label ?? ''}
								logsToggle={nodeKind === 'result'}
								testJob={job}
								disableMock
								disableHistory
								customEmptyJobMessage={nodeKind === 'result'
									? 'Test the flow to see results'
									: undefined}
							/>
						{/snippet}
					</OutputPicker>
				{/if}
			</div>

			<div class="absolute text-sm right-12 -bottom-3 flex flex-row gap-1 z-10">
				{#if cache}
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
				{#if earlyStop}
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
		{/snippet}
		{#snippet previewButton()}
			{#if nodeKind === 'input' && !inTestSession}
				<!-- svelte-ignore a11y_no_static_element_interactions -->
				<div
					class="absolute top-1/2 -translate-y-[35px] -translate-x-[100%] -left-[0] flex py-4 justify-end w-fit px-2 min-w-32"
					onmouseenter={() => {
						hoverButton = true
					}}
					onmouseleave={() => {
						hoverButton = false
					}}
				>
					{#if outputPickerVisible && !isMultiSelected}
						<div transition:fade={{ duration: 100 }}>
							<FlowGraphPreviewButton
								{isRunning}
								hover={hoverButton}
								{selected}
								{onTestFlow}
								{onCancelTestFlow}
								{onOpenPreview}
								{onHideJobStatus}
								{individualStepTests}
								{job}
								{showJobStatus}
								{flowHasChanged}
							/>
						</div>
					{/if}
				</div>
			{/if}
		{/snippet}
	</VirtualItemWrapper>
{/if}
