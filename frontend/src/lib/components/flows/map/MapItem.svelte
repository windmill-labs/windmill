<script lang="ts">
	import { Button } from '$lib/components/common'
	import type { FlowModule, Job } from '$lib/gen'
	import { createEventDispatcher, getContext } from 'svelte'
	import FlowModuleSchemaItem from './FlowModuleSchemaItem.svelte'
	import FlowModuleIcon from '../FlowModuleIcon.svelte'
	import { prettyLanguage } from '$lib/common'
	import { msToCompactDuration, type Item } from '$lib/utils'
	import FlowJobsMenu from './FlowJobsMenu.svelte'
	import { getFlowTestSession } from '../testing/flowTestSession.svelte'
	import { type OnSelectedIteration } from '$lib/components/graph/graphBuilder.svelte'
	import { describeStepSettings } from '$lib/components/flows/flowStepSettings'
	import { checkIfParentLoop } from '$lib/components/flows/utils.svelte'
	import type { FlowEditorContext } from '$lib/components/flows/types'
	import { twMerge } from 'tailwind-merge'
	import type { FlowNodeState } from '$lib/components/graph'
	import type { ModuleActionInfo } from '$lib/components/flows/flowDiff'
	import type { AssetWithAltAccessType } from '$lib/components/assets/lib'
	import { getGraphContext } from '$lib/components/graph/graphContext'
	import { nextMock } from '../flowMock'
	import { Bug } from 'lucide-svelte'
	import { defaultScriptLanguages, flowPathToHref, scriptPathToHref } from '$lib/scripts'
	import { hubBaseUrlStore } from '$lib/stores'

	interface Props {
		moduleId: string
		mod: FlowModule
		insertable: boolean
		moduleAction: ModuleActionInfo | undefined
		annotation?: string | undefined
		annotationTitle?: string | undefined
		sideAnnotation?: string | undefined
		sideAnnotationTitle?: string | undefined
		nodeState?: FlowNodeState
		duration_ms?: number | undefined
		/** What the step did in the run the flow editor has on screen, in a word or as the time it
		 * took. It takes the place of `duration_ms`, above the node. */
		runNote?: string | undefined
		/** A promise when the tooltip names something that has to be loaded. */
		runNoteTitle?: string | Promise<string> | undefined
		/** The iteration picker shows this total when the item has no label. */
		editorIterations?: { total: number | undefined } | undefined
		retries?: number | undefined
		/** In a run, while its concurrency limit holds the step back. */
		held?: { since?: string; nextCheck?: Date | string }
		flowJobs:
			| {
					flowJobs: string[]
					selected: number
					flowJobsSuccess: (boolean | undefined)[]
					flowJobsLabels?: (string | null)[]
					selectedManually: boolean | undefined
			  }
			| undefined
		/** The attempts of a retried step, picked like a loop's iterations. */
		attempts?:
			| {
					flowJobs: string[]
					selected: number
					flowJobsSuccess: (boolean | undefined)[]
			  }
			| undefined
		editMode?: boolean
		/** Whether the step's mock applies to what the graph shows: in a run, whether it was used; on
		 * a deployed flow, whether deployed runs use it. A pin shows only where it applies, which is
		 * what tells a test-runs pin from an every-run one. Undefined in the editor. */
		mockApplied?: boolean
		onSelectedIteration: OnSelectedIteration
		onSelect: (id: string | FlowModule) => void
		onTestUpTo?: ((id: string) => void) | undefined
		onUpdateMock?: (detail: {
			id: string
			mock: { enabled: boolean; return_value?: unknown; preview_only?: boolean }
		}) => void
		onEditInput?: (moduleId: string, key: string) => void
		flowJob?: Job | undefined
		isOwner?: boolean
		maximizeSubflow?: () => void
		menuItems?: Item[]
		/** The step is the flow's error handler, drawn in a run with the bug icon its header button uses. */
		errorHandler?: boolean
		/** The resources and files the step's code reads or writes. */
		assets?: AssetWithAltAccessType[]
	}

	let {
		onSelectedIteration,
		moduleId,
		mod = $bindable(),
		insertable,
		moduleAction = undefined,
		annotation = undefined,
		annotationTitle = undefined,
		sideAnnotation = undefined,
		sideAnnotationTitle = undefined,
		nodeState,
		duration_ms = undefined,
		runNote = undefined,
		runNoteTitle = undefined,
		editorIterations = undefined,
		retries = undefined,
		held = undefined,
		flowJobs,
		attempts = undefined,
		editMode = false,
		mockApplied = undefined,
		onSelect,
		onTestUpTo,
		onUpdateMock,
		onEditInput,
		flowJob,
		isOwner = false,
		maximizeSubflow,
		menuItems = undefined,
		errorHandler = false,
		assets = undefined
	}: Props = $props()

	const graph = getGraphContext()
	const { selectionManager, moveManager } = graph

	const flowEditorContext = getContext<FlowEditorContext | undefined>('FlowEditorContext')
	const session = getFlowTestSession()
	const { flowStore } = flowEditorContext || {}

	const dispatch = createEventDispatcher<{
		delete: CustomEvent<MouseEvent>
		select: string
		newBranch: { id: string }
		move: { module: FlowModule } | undefined
	}>()

	let itemProps = $derived({
		runModule: graph.runView ? mod : undefined,
		selected: selectionManager && selectionManager.isNodeSelected(mod.id),
		mock: mockApplied === false ? undefined : mod.mock,
		settings: describeStepSettings(mod).filter((s) => s.configured),
		assets
	})

	let parentLoop = $derived(
		flowStore?.val && mod ? checkIfParentLoop(flowStore.val, mod.id) : undefined
	)

	// `mod` is the flow's own module, so the default must be taken here, from the mock as it was.
	function updateMock(next: { enabled: boolean; return_value?: unknown; preview_only?: boolean }) {
		const mock = nextMock(mod.mock, next)
		mod.mock = mock
		onUpdateMock?.({ id: mod.id, mock })
	}

	function handlePointerDown(e: CustomEvent<PointerEvent>) {
		// Only handle left clicks (button 0)
		if (e.detail.button === 0) {
			onSelect(mod.id)
		}
	}

	/** Whether this module should be faded because it or its parent subflow is being moved/dragged */
	let isPartOfMovingSubflow = $derived(moveManager?.draggedNodeIds?.has(mod.id) ?? false)

	let fadedClass = $derived(
		isPartOfMovingSubflow
			? moveManager?.movingModuleId
				? 'opacity-50'
				: moveManager?.dragging
					? 'opacity-30'
					: ''
			: ''
	)
</script>

{#if mod}
	<div class="relative">
		{#if moveManager?.movingModuleId == mod.id && !moveManager?.movingIds?.includes(mod.id)}
			<div class="absolute z-10 inset-0 flex items-center justify-center">
				<Button variant="accent" on:click={() => dispatch('move')} size="xs" destructive>
					Cancel move
					<kbd class="ml-1 text-2xs opacity-60 font-mono">Esc</kbd>
				</Button>
			</div>
		{/if}

		{#if runNote}
			{#await runNoteTitle}
				{@render runNoteMark(undefined)}
			{:then title}
				{@render runNoteMark(title)}
			{/await}
		{:else if duration_ms}
			<div
				class={twMerge(
					'absolute z-5 right-0 -top-4 center-center text-primary text-2xs',
					editMode ? 'text-gray-400 dark:text-gray-500 text-2xs font-normal mr-2 right-16' : ''
				)}
			>
				{msToCompactDuration(duration_ms)}
			</div>
		{/if}
		{#if sideAnnotation && sideAnnotation != ''}
			<div
				title={sideAnnotationTitle}
				class="nodrag nopan absolute z-10 left-full ml-2 top-1/2 -translate-y-1/2 whitespace-nowrap text-2xs text-secondary cursor-default"
			>
				{sideAnnotation}
			</div>
		{/if}
		{#if annotation && annotation != ''}
			<div
				title={annotationTitle}
				class={twMerge(
					'absolute z-10 left-0 -top-4 center-center text-2xs font-normal text-secondary',
					editMode ? '-top-4 text-gray-400 dark:text-gray-500 text-xs font-normal' : ''
				)}
			>
				{annotation}
			</div>
		{/if}
		{#if flowJobs && !insertable && !editorIterations && (mod.value.type === 'forloopflow' || mod.value.type === 'whileloopflow')}
			<div class="absolute right-8 z-50 -top-5">
				<FlowJobsMenu
					{moduleId}
					id={mod.id}
					{onSelectedIteration}
					flowJobsSuccess={flowJobs.flowJobsSuccess}
					flowJobsLabels={flowJobs.flowJobsLabels}
					flowJobs={flowJobs.flowJobs}
					selected={flowJobs.selected}
					selectedManually={flowJobs.selectedManually}
				/>
			</div>
		{:else if flowJobs && editorIterations && (mod.value.type === 'forloopflow' || mod.value.type === 'whileloopflow')}
			{@const item =
				flowJobs.flowJobsLabels?.[
					flowJobs.selected === -1 ? flowJobs.flowJobs.length - 1 : flowJobs.selected
				]}
			{@const count =
				(editMode && session?.iterationCount(moduleId)) ||
				`of ${editorIterations.total ?? flowJobs.flowJobs.length}`}
			<!-- On the left: the move handle and the node's menu take the right in the editor. The
			     offset leaves room for the picker's lock, drawn to its left, beside a step warning. -->
			<!-- svelte-ignore a11y_no_static_element_interactions -->
			<div
				class="nodrag nopan absolute left-10 -top-5 z-50 flex items-center gap-1"
				onpointerdown={(e) => e.stopPropagation()}
				onclick={(e) => e.stopPropagation()}
				onkeydown={(e) => {
					if (e.key === 'Enter' || e.key === ' ') e.stopPropagation()
				}}
			>
				<div class="relative">
					<FlowJobsMenu
						{moduleId}
						id={mod.id}
						{onSelectedIteration}
						flowJobsSuccess={flowJobs.flowJobsSuccess}
						flowJobsLabels={flowJobs.flowJobsLabels}
						flowJobs={flowJobs.flowJobs}
						selected={flowJobs.selected}
						selectedManually={flowJobs.selectedManually}
					/>
				</div>
				<span
					class="max-w-24 truncate bg-surface-secondary text-2xs text-secondary"
					title={item ? `${item} · ${count}` : count}
				>
					{item || count}
				</span>
			</div>
		{/if}

		<div class={fadedClass}>
			{#if mod.value.type === 'forloopflow' || mod.value.type === 'whileloopflow'}
				<FlowModuleSchemaItem
					deletable={insertable}
					{editMode}
					{moduleAction}
					{menuItems}
					label={`${
						mod.summary || (mod.value.type == 'forloopflow' ? 'For each item' : 'While loop')
					}  ${mod.value.parallel ? '(parallel)' : ''} ${
						mod.value.skip_failures
							? mod.value.failure_threshold?.type === 'static'
								? `(skip failures, stop at ${mod.value.failure_threshold.value})`
								: mod.value.failure_threshold
									? '(skip failures, failure threshold)'
									: '(skip failures)'
							: ''
					} ${mod.value.squash ? '(squash)' : ''}`}
					id={mod.id}
					on:changeId
					on:move
					on:delete
					on:pointerdown={handlePointerDown}
					onUpdateMock={updateMock}
					{...itemProps}
					{nodeState}
					warningMessage={mod?.value?.type === 'forloopflow' &&
					mod?.value?.iterator?.type === 'javascript' &&
					mod?.value?.iterator?.expr === ''
						? 'Iterator expression is empty'
						: ''}
					alwaysShowOutputPicker={!mod.id.startsWith('subflow:')}
					loopStatus={{ type: 'self', flow: mod.value.type }}
					{onTestUpTo}
				>
					{#snippet icon()}
						<FlowModuleIcon module={mod} />
					{/snippet}
				</FlowModuleSchemaItem>
			{:else if mod.value.type === 'branchone'}
				<FlowModuleSchemaItem
					deletable={insertable}
					{editMode}
					{moduleAction}
					{menuItems}
					on:changeId
					on:delete
					on:move
					on:pointerdown={handlePointerDown}
					onUpdateMock={updateMock}
					alwaysShowOutputPicker
					{...itemProps}
					id={mod.id}
					label={mod.summary || 'Choose a path'}
					{nodeState}
					{onTestUpTo}
				>
					{#snippet icon()}
						<FlowModuleIcon module={mod} />
					{/snippet}
				</FlowModuleSchemaItem>
			{:else if mod.value.type === 'branchall'}
				<FlowModuleSchemaItem
					deletable={insertable}
					{editMode}
					{moduleAction}
					{menuItems}
					on:changeId
					on:delete
					on:move
					on:pointerdown={handlePointerDown}
					onUpdateMock={updateMock}
					alwaysShowOutputPicker
					id={mod.id}
					{...itemProps}
					label={mod.summary ||
						`Run all branches${!graph.compactNodes && mod.value.parallel ? ' (parallel)' : ''}`}
					{nodeState}
					{onTestUpTo}
				>
					{#snippet icon()}
						<FlowModuleIcon module={mod} />
					{/snippet}
				</FlowModuleSchemaItem>
			{:else}
				<FlowModuleSchemaItem
					{retries}
					{held}
					attempts={attempts && !insertable
						? {
								jobs: attempts.flowJobs,
								success: attempts.flowJobsSuccess,
								selected: attempts.selected,
								moduleId,
								onSelectedIteration
							}
						: undefined}
					{editMode}
					{moduleAction}
					{menuItems}
					on:changeId
					on:pointerdown={handlePointerDown}
					on:delete
					on:move
					onUpdateMock={updateMock}
					deletable={insertable}
					id={mod.id}
					{...itemProps}
					{nodeState}
					label={mod.summary ||
						(mod.value.type === 'aiagent' ? (mod.value.agent ?? 'AI Agent') : undefined) ||
						(mod.value.type === 'aidecision' ? 'AI Decision' : undefined) ||
						(mod.id === 'preprocessor'
							? 'Preprocessor'
							: mod.id.startsWith('failure')
								? 'Error Handler'
								: undefined) ||
						(`path` in mod.value ? mod.value.path : undefined) ||
						(mod.value.type === 'rawscript'
							? `${defaultScriptLanguages[mod.value.language] ?? prettyLanguage(mod.value.language)} script`
							: 'To be defined')}
					path={`path` in mod.value ? mod.value.path : ''}
					pathHref={mod.value.type === 'script' && mod.value.path
						? scriptPathToHref(mod.value.path, $hubBaseUrlStore)
						: mod.value.type === 'flow' && mod.value.path
							? flowPathToHref(mod.value.path)
							: undefined}
					alwaysShowOutputPicker={!mod.id.startsWith('subflow:') && mod.id !== 'preprocessor'}
					loopStatus={parentLoop ? { type: 'inside', flow: parentLoop.type } : undefined}
					inputTransform={mod.value.type !== 'identity' ? mod.value.input_transforms : undefined}
					{onTestUpTo}
					{onEditInput}
					{flowJob}
					{isOwner}
					enableTestRun
					{maximizeSubflow}
				>
					{#snippet icon()}
						{@const size =
							mod.value.type === 'script' && mod.value.path.startsWith('hub/')
								? 20
								: mod.value.type === 'script'
									? 14
									: 16}
						{#if errorHandler}
							<Bug size={16} class="text-red-400 dark:text-red-500" />
						{:else}
							<FlowModuleIcon module={mod} {size} />
						{/if}
					{/snippet}
				</FlowModuleSchemaItem>
			{/if}
		</div>
	</div>
{/if}

{#snippet runNoteMark(title: string | undefined)}
	<div
		{title}
		class="absolute -top-4 right-16 mr-2 flex cursor-default items-center gap-1 whitespace-nowrap text-2xs text-secondary"
	>
		{runNote}
	</div>
{/snippet}
