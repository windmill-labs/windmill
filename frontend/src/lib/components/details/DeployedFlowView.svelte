<!--
@component
The flow's own page in the flow editor's layout: the deployed flow on the graph, Flow details
beside it and Run history kept open. A run started here, or opened from the history, shows on
the graph and in the panel as a test does in the editor. The page's context and test session
come from the caller, which also owns the run they start.
-->
<script lang="ts">
	import { getContext, setContext, type Snippet } from 'svelte'
	import { Pane, Splitpanes } from 'svelte-splitpanes'
	import type { Flow, FlowModule } from '$lib/gen'
	import FlowGraphV2 from '$lib/components/graph/FlowGraphV2.svelte'
	import TabFade from '$lib/components/common/tabs/TabFade.svelte'
	import { schemaInputNames } from '$lib/components/graph/flowEndpointLabel'
	import FlowGraphViewerStep from '$lib/components/FlowGraphViewerStep.svelte'
	import type { ModuleActionInfo } from '$lib/components/flows/flowDiff'
	import { collectAllFlowModuleIds, findModuleInFlow } from '$lib/components/flows/flowTree'
	import type { FlowEditorContext, FlowPanelDetachContext } from '$lib/components/flows/types'
	import FlowPanelBreadcrumb from '$lib/components/flows/testing/FlowPanelBreadcrumb.svelte'
	import FlowRunBars from '$lib/components/flows/testing/FlowRunBars.svelte'
	import FlowRunHistory from '$lib/components/flows/testing/FlowRunHistory.svelte'
	import FlowRunOverview from '$lib/components/flows/testing/FlowRunOverview.svelte'
	import FlowTestSessionHost from '$lib/components/flows/testing/FlowTestSessionHost.svelte'
	import ViewedRunStep from '$lib/components/flows/testing/ViewedRunStep.svelte'
	import { getFlowTestSession } from '$lib/components/flows/testing/flowTestSession.svelte'
	import { getLocalSetting, storeLocalSetting } from '$lib/utils'

	interface Props {
		flow: Flow
		workspace: string | undefined
		/** Over Flow details: what the page has to say about the flow, such as a failed deploy. */
		notices?: Snippet
		/** The triggers panel, opened from Flow details or the graph's start node. */
		triggers: Snippet
	}

	let { flow, workspace, notices, triggers }: Props = $props()

	const session = getFlowTestSession()!
	const { selectionManager, flowStore } = getContext<FlowEditorContext>('FlowEditorContext')
	const selectedId = $derived(selectionManager.getSelectedId())
	// What the panel shows, for it to fade in each new one, as the editor's panel does.
	const panelPage = $derived(session.viewing ? `${session.job?.id}:${selectedId}` : selectedId)

	// Run history is open beside a flow that has runs, the runs being what this page is about. A
	// flow without any gives its graph the room until its first run. Opening or closing it holds
	// for every flow's page after.
	const HISTORY_SETTING = 'flowPageRunHistory'
	const storedHistory = getLocalSetting(HISTORY_SETTING)
	let historyChoice = $state<boolean | undefined>(
		storedHistory === undefined || storedHistory === null ? undefined : storedHistory === 'open'
	)
	let hasRuns = $state(true)
	const historyOpen = $derived(historyChoice ?? hasRuns)
	function toggleHistory() {
		historyChoice = !historyOpen
		storeLocalSetting(HISTORY_SETTING, historyChoice ? 'open' : 'closed')
	}
	let historyPane = $state<HTMLDivElement>()
	let historyOverlay = $state<HTMLDivElement>()
	let historyHost = $state<HTMLDivElement>()
	let fallbackHistory = $state<HTMLDivElement>()
	setContext<FlowPanelDetachContext>('flowPanelDetach', {
		claim: (host) => {
			if (host) historyHost = host
			return () => {
				if (historyHost === host) historyHost = undefined
			}
		},
		modalOpen: () => false,
		close: () => {},
		enabled: () => false,
		preference: () => 'auto',
		setPreference: () => {}
	})

	let width = $state(0)
	let graphHeight = $state(0)

	// The run on screen draws the steps it ran, which an older version may not share.
	const ran = $derived(session.viewing ? session.job?.raw_flow : undefined)
	const shown = $derived(ran ?? flow.value)
	const runOnScreen = $derived(session.visibleRunId ? session.job : undefined)

	// Always an object: the graph keeps the last actions it was given until it gets others.
	const moduleActions = $derived.by(() => {
		const actions: Record<string, ModuleActionInfo> = {}
		const changed = ran ? session.editedSteps?.changed : undefined
		if (!changed?.size) return actions
		const current = new Set(collectAllFlowModuleIds(flowStore.val.value))
		for (const id of changed) {
			actions[id] = { action: current.has(id) ? 'modified' : 'removed' }
		}
		return actions
	})

	const step = $derived.by((): FlowModule | undefined => {
		if (!selectedId) return undefined
		if (selectedId === 'failure') return shown.failure_module
		if (selectedId === 'preprocessor') return shown.preprocessor_module
		return findModuleInFlow(shown, selectedId) ?? undefined
	})

	// Flow details takes the room first, then the graph, which keeps a third of the page: the page
	// is read and run from the panel, and the graph scales itself down to fit.
	const sizes = $derived.by(() => {
		if (!width) return { graph: 34, panel: 40, history: historyOpen ? 26 : 0 }
		const history = historyOpen ? Math.min(380, 0.28 * width) : 0
		const graph = Math.max(0.3 * width, width - history - Math.max(440, 0.4 * width))
		const percent = (px: number) => (100 * px) / width
		return {
			graph: percent(graph),
			history: percent(history),
			panel: 100 - percent(graph) - percent(history)
		}
	})
</script>

<FlowTestSessionHost {session} />

<div class="relative h-full min-h-0 w-full border-t" bind:clientWidth={width}>
	<Splitpanes class="session-splitter">
		<Pane size={sizes.graph} minSize={20} class="relative h-full">
			<div class="h-full bg-surface-secondary" bind:clientHeight={graphHeight}>
				{#if graphHeight}
					{#key ran ? session.job?.id : 'deployed'}
						<FlowGraphV2
							{selectionManager}
							{workspace}
							triggerNode
							compact
							scroll
							download
							controlsPosition="bottom"
							readOnlyCanvas
							minHeight={graphHeight}
							maxHeight={graphHeight}
							inputNames={schemaInputNames(flow.schema)}
							chatInputEnabled={!!shown.chat_input_enabled}
							path={flow.path}
							linkedToolsPath={runOnScreen ? `job:${runOnScreen.id}` : undefined}
							flowModuleStates={runOnScreen ? session.moduleStates : undefined}
							inspectedJob={runOnScreen}
							keptSteps={session.keptSteps}
							runDone={runOnScreen?.type === 'CompletedJob'}
							onSelectedIteration={session.selectIteration}
							earlyStop={shown.skip_expr !== undefined}
							cache={shown.cache_ttl !== undefined}
							modules={shown.modules ?? []}
							notes={shown.notes ?? []}
							groups={shown.groups}
							failureModule={shown.failure_module}
							preprocessorModule={shown.preprocessor_module}
							{moduleActions}
							allowSimplifiedPoll={false}
						/>
					{/key}
				{/if}
			</div>
		</Pane>
		<Pane size={sizes.panel} minSize={25} class="flow-details relative !overflow-hidden">
			<div class="flex h-full flex-col bg-surface">
				<FlowRunBars />
				<!-- As in the editor: a panel without a card header (triggers, a step's definition) gets
				     the way back and the history button from this strip. -->
				<div class="flex shrink-0 items-center gap-1 px-4 py-2" class:hidden={!!historyHost}>
					{#if !historyHost}
						<FlowPanelBreadcrumb />
						<span class="mr-auto text-sm font-semibold text-emphasis">Flow</span>
					{/if}
					<div bind:this={fallbackHistory}></div>
				</div>
				<FlowRunHistory
					historyPane={historyOpen ? historyPane : undefined}
					overlayHost={historyOverlay}
					triggerHost={historyHost ?? fallbackHistory}
					onTogglePanel={toggleHistory}
					onLoaded={(count) => (hasRuns = count > 0)}
				/>
				<div class="min-h-0 flex-1 overflow-auto">
					{@render notices?.()}
					<TabFade key={panelPage} exclusive class="h-full">
						{#if session.viewing && !(selectedId && ran && findModuleInFlow(ran, selectedId))}
							<FlowRunOverview />
						{:else if selectedId === 'Trigger'}
							{@render triggers()}
						{:else if step}
							{#if session.viewing || (runOnScreen?.raw_flow && session.moduleStates[step.id])}
								<ViewedRunStep stepId={step.id}>
									{#snippet definition()}
										<FlowGraphViewerStep
											schema={flow.schema}
											stepDetail={step}
											{workspace}
											noHeader
										/>
									{/snippet}
								</ViewedRunStep>
							{:else}
								<div class="flex h-full min-h-0 flex-col p-2">
									<FlowGraphViewerStep schema={flow.schema} stepDetail={step} {workspace} />
								</div>
							{/if}
						{:else}
							<FlowRunOverview />
						{/if}
					</TabFade>
				</div>
			</div>
		</Pane>
		{#if historyOpen}
			<Pane size={sizes.history} minSize={15} class="!overflow-hidden">
				<div class="h-full border-l" bind:this={historyPane}></div>
			</Pane>
		{/if}
	</Splitpanes>
	<!-- As in the editor: clipped, not a scroll container, for the closed list past the edge. -->
	<div class="pointer-events-none absolute inset-0 z-40 overflow-clip" bind:this={historyOverlay}
	></div>
</div>
