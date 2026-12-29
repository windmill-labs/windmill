<script lang="ts">
	import type { FlowModule, FlowValue, TriggersCount } from '$lib/gen'
	import type { TriggerContext } from '$lib/components/triggers'
	import { Triggers } from '$lib/components/triggers/triggers.svelte'

	import { createEventDispatcher, hasContext, setContext, type Snippet } from 'svelte'
	import { writable } from 'svelte/store'
	import { twMerge } from 'tailwind-merge'

	import FlowGraphViewerStep from './FlowGraphViewerStep.svelte'
	import FlowGraphV2 from './graph/FlowGraphV2.svelte'
	import { SelectionManager } from './graph/selectionUtils.svelte'
	import { dfs } from './flows/dfs'
	import { untrack } from 'svelte'
	import { publishLinkedAgentTools } from './flows/flowState'
	import { linkedToolsScope } from './flows/linkedAgentToolsStore.svelte'
	import { useOperatingWorkspace } from '$lib/components/operatingWorkspace.svelte'
	import type { ExpandedSubflow } from './graph/graphBuilder.svelte'
	import { resolveLoadedExpandedSubflowStep } from './flows/expandedSubflowStep'

	const operatingWorkspace = useOperatingWorkspace()

	export interface FlowStepSelection {
		stepDetail?: FlowModule | string
		/** Subflows crossed to reach `stepDetail`, set when it is inside an expanded subflow. */
		subflowPathChain?: string[]
	}

	interface Props extends FlowStepSelection {
		flow: {
			summary: string
			description?: string
			value: FlowValue
			schema?: any
			path?: string
		}
		overflowAuto?: boolean
		noSide?: boolean
		/** Let the reader dismiss the details pane. In compact mode it opens only on selection. */
		closableDetails?: boolean
		download?: boolean
		onExpand?: (selection: FlowStepSelection) => void
		noGraph?: boolean
		/** A caller can supply a passive entry point when it invokes the flow directly. */
		triggerNode?: boolean | Snippet
		workspace?: string | undefined
		minHeight?: number
		noBorder?: boolean
		hideDefaultInputs?: boolean
		provideTriggerContext?: boolean
		fillAvailableHeight?: boolean
		/** Cap the canvas at the available height, so a tall flow pans inside it rather than
		 * adding a scrollbar next to the page's. Only applies with `fillAvailableHeight`. */
		capToAvailableHeight?: boolean
	}

	let {
		flow,
		overflowAuto = false,
		noSide = false,
		closableDetails = false,
		download = false,
		onExpand,
		noGraph = false,
		triggerNode = false,
		stepDetail = $bindable(undefined),
		subflowPathChain = $bindable(),
		workspace = $operatingWorkspace,
		minHeight = 400,
		noBorder = false,
		hideDefaultInputs = false,
		provideTriggerContext = false,
		fillAvailableHeight = false,
		capToAvailableHeight = false
	}: Props = $props()

	let availableHeight = $state(0)
	let availableWidth = $state(0)
	let expandedSubflows: Record<string, ExpandedSubflow> = $state({})
	const selectionManager = new SelectionManager()
	let detailsDismissed = $state(false)
	// Reserve at least 400px each for the canvas and the schema or step inspector.
	const compact = $derived(closableDetails && availableWidth < 800)
	const showDefaultInputs = $derived(!hideDefaultInputs && !compact && !detailsDismissed)
	const showDetails = $derived(!noSide && (stepDetail !== undefined || showDefaultInputs))

	function closeDetails() {
		detailsDismissed = true
		stepDetail = undefined
		subflowPathChain = undefined
		selectionManager.selectId('settings')
	}

	if (untrack(() => provideTriggerContext) && !hasContext('TriggerContext')) {
		const triggersCount = writable<TriggersCount | undefined>(undefined)
		setContext<TriggerContext>('TriggerContext', {
			triggersCount,
			simplifiedPoll: writable(false),
			showCaptureHint: writable(undefined),
			triggersState: new Triggers()
		})
	}

	const dispatch = createEventDispatcher()

	// A bucket of this viewer's own, never the editor's. Both are keyed by (workspace, flow path), so
	// a viewer mounted over the flow being edited — the version-history drawer, which renders the
	// same path — would otherwise publish its deployed tools into the editor's bucket and replace the
	// drafted tool nodes there. The editor's graph has to keep showing the tools a preview would
	// actually run, and nothing republishes when the drawer closes. `FlowStatusViewerInner` scopes
	// itself the same way, with `job:<id>`.
	let linkedToolsPath = $derived(`view:${flow?.path ?? ''}`)

	// This read-only viewer doesn't run initFlowState, so linked agents' tools would otherwise never
	// resolve. Resolve them for display, keyed by module id. Best-effort: publishLinkedAgentTools
	// swallows access errors and publishes [], so an inaccessible agent simply shows no tool nodes
	// (its label still names the link) — this never affects a run.
	$effect(() => {
		// Flow modules only: resource-imported tool ids are not flow-global, so publishing a nested
		// linked agent under its bare id would supersede a top-level step that happens to share it.
		const modules = dfs(flow?.value?.modules ?? [], (m) => m, { skipToolNodes: true })
		const ws = workspace
		untrack(() => {
			for (const m of modules) {
				const value = m?.value as { type?: string; agent?: string } | undefined
				if (value?.type === 'aiagent' && value.agent) {
					// Without the draft: this viewer shows a deployed flow or a past run, both of which
					// used the deployed agent.
					publishLinkedAgentTools(
						value.agent,
						ws,
						linkedToolsScope(ws, linkedToolsPath),
						m.id,
						false
					)
				}
			}
		})
	})
</script>

<div
	bind:clientHeight={availableHeight}
	bind:clientWidth={availableWidth}
	class="w-full h-full min-h-0 {closableDetails ? 'relative flex' : 'grid grid-cols-3'}"
>
	{#if !noGraph}
		<div
			class="{closableDetails
				? 'min-w-0 flex-1'
				: showDetails
					? 'sm:col-span-2 col-span-3'
					: 'col-span-3'} w-full h-full min-h-0 max-h-full"
			class:overflow-auto={overflowAuto}
			class:border={!noBorder}
			inert={compact && showDetails}
		>
			<FlowGraphV2
				{selectionManager}
				{triggerNode}
				allowSimplifiedPoll={typeof triggerNode !== 'function'}
				earlyStop={flow?.value?.skip_expr !== undefined}
				cache={flow?.value?.cache_ttl !== undefined}
				path={flow?.path}
				{linkedToolsPath}
				{download}
				onExpand={onExpand && (() => onExpand?.({ stepDetail, subflowPathChain }))}
				minHeight={fillAvailableHeight ? Math.max(minHeight, availableHeight) : minHeight}
				maxHeight={fillAvailableHeight && capToAvailableHeight
					? Math.max(minHeight, availableHeight)
					: undefined}
				fitOnLoad={fillAvailableHeight && capToAvailableHeight}
				{workspace}
				modules={flow?.value?.modules}
				failureModule={flow?.value?.failure_module}
				preprocessorModule={flow?.value?.preprocessor_module}
				notes={flow?.value?.notes}
				groups={flow?.value?.groups}
				bind:expandedSubflows
				onSelect={(nodeId) => {
					subflowPathChain = undefined
					if (nodeId === 'Trigger') {
						if (closableDetails) stepDetail = undefined
						dispatch('triggerDetail')
						return
					} else if (nodeId === 'failure') {
						stepDetail = flow?.value?.failure_module
					} else if (nodeId === 'preprocessor') {
						stepDetail = flow?.value?.preprocessor_module
					} else if (typeof nodeId === 'string' && nodeId.startsWith('subflow:')) {
						const resolved = resolveLoadedExpandedSubflowStep(
							nodeId,
							flow?.value?.modules ?? [],
							expandedSubflows
						)
						stepDetail = resolved?.module
						subflowPathChain = resolved?.pathChain
					} else {
						stepDetail = dfs(flow?.value?.modules ?? [], (m) => m).find((m) => m?.id === nodeId)
					}
					stepDetail = stepDetail ?? nodeId
					dispatch('select', stepDetail)
				}}
			/>
		</div>
	{/if}
	{#if showDetails}
		<div
			class={twMerge(
				'flex-col h-full min-h-0',
				closableDetails
					? compact
						? 'absolute inset-0 z-10 flex bg-surface'
						: 'flex w-1/2 max-w-md min-w-0 shrink-0 border-l border-border-light'
					: 'relative w-full border-r border-b border-t p-2 pt-0 overflow-auto hidden sm:flex gap-4',
				!fillAvailableHeight && 'min-h-[150px] max-h-[90vh]',
				noGraph ? 'border-0 w-max' : ''
			)}
		>
			<FlowGraphViewerStep
				schema={flow?.schema}
				{stepDetail}
				{subflowPathChain}
				{hideDefaultInputs}
				{workspace}
				embedded={closableDetails}
				onBack={closableDetails ? closeDetails : undefined}
			/>
		</div>
	{/if}
</div>
