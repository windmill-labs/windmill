<script lang="ts">
	import { Button } from '$lib/components/common'
	import type { FlowModule, Job } from '$lib/gen'
	import { createEventDispatcher, getContext } from 'svelte'
	import FlowModuleSchemaItem from './FlowModuleSchemaItem.svelte'
	import { draftableScriptPath, getLinkedDraftsContext } from '../linkedDrafts.svelte'
	import { normalizeAgentRef } from '../linkedAgentDrafts'
	import FlowModuleIcon from '../FlowModuleIcon.svelte'
	import { prettyLanguage } from '$lib/common'
	import { msToCompactDuration, type Item } from '$lib/utils'
	import FlowJobsMenu from './FlowJobsMenu.svelte'
	import { type OnSelectedIteration } from '$lib/components/graph/graphBuilder.svelte'
	import { describeStepSettings } from '$lib/components/flows/flowStepSettings'
	import { checkIfParentLoop } from '$lib/components/flows/utils.svelte'
	import type { FlowEditorContext } from '$lib/components/flows/types'
	import { twMerge } from 'tailwind-merge'
	import type { FlowNodeState } from '$lib/components/graph'
	import type { ModuleActionInfo } from '$lib/components/flows/flowDiff'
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
		errorHandler = false
	}: Props = $props()

	const { selectionManager, moveManager } = getGraphContext()

	const flowEditorContext = getContext<FlowEditorContext | undefined>('FlowEditorContext')
	const { flowStore } = flowEditorContext || {}
	const linkedDrafts = getLinkedDraftsContext()

	let linkedDraft = $derived.by(() => {
		// A step of an expanded subflow runs as deployed: drafts apply to the edited flow only.
		if (mod.id.startsWith('subflow:')) return undefined
		const v = mod.value
		const scriptPath = draftableScriptPath(mod)
		const ref = scriptPath
			? { kind: 'script' as const, path: scriptPath }
			: v.type === 'aiagent' && v.agent
				? { kind: 'agent' as const, path: normalizeAgentRef(v.agent) }
				: undefined
		return ref && linkedDrafts?.has(ref.kind, ref.path) ? ref : undefined
	})

	const dispatch = createEventDispatcher<{
		delete: CustomEvent<MouseEvent>
		select: string
		newBranch: { id: string }
		move: { module: FlowModule } | undefined
	}>()

	let itemProps = $derived({
		selected: selectionManager && selectionManager.isNodeSelected(mod.id),
		mock: mockApplied === false ? undefined : mod.mock,
		settings: describeStepSettings(mod).filter((s) => s.configured)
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

		{#if duration_ms}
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
				class="nodrag nopan absolute z-10 left-full ml-2 top-1/2 -translate-y-1/2 whitespace-nowrap text-2xs text-tertiary cursor-default"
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
		{#if flowJobs && !insertable && (mod.value.type === 'forloopflow' || mod.value.type === 'whileloopflow')}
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
		{/if}

		<div class={fadedClass}>
			{#if mod.value.type === 'forloopflow' || mod.value.type === 'whileloopflow'}
				<FlowModuleSchemaItem
					deletable={insertable}
					{editMode}
					{moduleAction}
					{menuItems}
					label={`${
						mod.summary || (mod.value.type == 'forloopflow' ? 'For loop' : 'While loop')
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
			{:else if mod.value.type === 'branchone' || mod.value.type === 'trycatch'}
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
					label={mod.summary || (mod.value.type === 'trycatch' ? 'Try/catch' : 'Run one branch')}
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
					label={mod.summary || `Run all branches${mod.value.parallel ? ' (parallel)' : ''}`}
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
					{linkedDraft}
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
