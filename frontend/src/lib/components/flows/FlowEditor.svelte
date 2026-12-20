<script lang="ts">
	import { Pane, Splitpanes } from 'svelte-splitpanes'
	import Disposable from '$lib/components/common/drawer/Disposable.svelte'
	import FlowEditorPanel from './content/FlowEditorPanel.svelte'
	import FlowStart from './content/FlowStart.svelte'
	import { agentEditorTarget, type AgentEditorTarget } from './agentEditorStore.svelte'
	import AgentEditorModal from './content/AgentEditorModal.svelte'
	import { repointLinkedAgent } from './linkedAgentDrafts'
	import FlowModuleSchemaMap from './map/FlowModuleSchemaMap.svelte'
	import type { OpenInSessionSource } from '$lib/components/sessions/OpenInSessionButton.svelte'
	import WindmillIcon from '../icons/WindmillIcon.svelte'
	import { Skeleton, TabFade } from '../common'
	import { getContext, onMount, setContext, tick, untrack } from 'svelte'
	import { sendUserToast } from '$lib/toast'
	import type { FlowEditorContext, FlowPanelDetachContext } from './types'
	import { getOverlayHost } from '$lib/components/common/overlayHost.svelte'
	import Portal from '$lib/components/Portal.svelte'
	import { useFlowPanelMode } from './flowPanelMode.svelte'
	import { useFlowPanelPlacementTelemetry } from './flowEditorTelemetry'

	import { get, writable } from 'svelte/store'
	import type { PropPickerContext, FlowPropPickerConfig } from '$lib/components/prop_picker'
	import type { PickableProperties } from '$lib/components/flows/previousResults'
	import type { Flow, Job } from '$lib/gen'
	import type { Trigger } from '$lib/components/triggers/utils'
	import {
		AIChatManager,
		aiChatManager as singletonAiChatManager
	} from '../copilot/chat/AIChatManager.svelte'
	import { chatMemoryId } from '../copilot/chat/global/core'
	import { getEditorStoragePath } from '$lib/components/editorStoragePathContext'
	import { ApiError } from '$lib/gen'
	import type { GraphModuleState } from '../graph'
	import type { ModulesTestStates } from '../modulesTest.svelte'
	import type { StateStore } from '$lib/utils'
	import { collectFlowNodes } from './flowTree'
	import type { Snippet } from 'svelte'
	import { Button } from '../common'
	import ToggleButton from '../common/toggleButton-v2/ToggleButton.svelte'
	import ToggleButtonGroup from '../common/toggleButton-v2/ToggleButtonGroup.svelte'
	import { X } from 'lucide-svelte'
	import FlowPanelPlacementPicker from './common/FlowPanelPlacementPicker.svelte'
	import FlowPanelBreadcrumb from './testing/FlowPanelBreadcrumb.svelte'
	import FlowRunBars from './testing/FlowRunBars.svelte'
	import FlowRunHistory from './testing/FlowRunHistory.svelte'
	import ViewedRunBar from './testing/ViewedRunBar.svelte'
	import ViewedRunGraph from './testing/ViewedRunGraph.svelte'
	import { FLOW_OVERVIEW_ID } from '../graph/selectionUtils.svelte'
	import { getFlowTestSession } from './testing/flowTestSession.svelte'
	import { openSourceInSession } from '$lib/components/sessions/sessionSwitch.svelte'
	import { useOperatingWorkspace } from '$lib/components/operatingWorkspace.svelte'

	const operatingWorkspace = useOperatingWorkspace()
	const { flowStore, selectionManager, pathStore, opWorkspace, start, previewArgs } =
		getContext<FlowEditorContext>('FlowEditorContext')
	const editorStoragePath = getEditorStoragePath()
	// Flow paths repeat across workspaces, and a session keeps every tab it has visited alive, so two
	// editors can hold the same path at once. Both halves are needed to tell them apart.
	let editorWorkspace = $derived(opWorkspace?.() ?? $operatingWorkspace)
	function targetWorkspace(t: AgentEditorTarget): string | undefined {
		return t.workspace ?? $operatingWorkspace
	}

	const sessionScopedManager = getContext<AIChatManager>('aiChatManager')
	const aiChatManager = sessionScopedManager ?? singletonAiChatManager

	interface Props {
		loading: boolean
		disableStaticInputs?: boolean
		disableAi?: boolean
		disableSettings?: boolean
		disabledFlowInputs?: boolean
		smallErrorHandler?: boolean
		newFlow?: boolean
		showJobStatus?: boolean
		savedFlow?:
			| (Flow & {
					draft?: Flow | undefined
			  })
			| undefined
		onDeployTrigger?: (trigger: Trigger) => void
		onEditInput?: ((moduleId: string, key: string) => void) | undefined
		forceTestTab?: Record<string, boolean>
		highlightArg?: Record<string, string | undefined>
		showFlowAiButton?: boolean
		sessionOpen?: OpenInSessionSource
		localModuleStates?: Record<string, GraphModuleState>
		testModuleStates?: ModulesTestStates
		isOwner?: boolean
		onTestFlow?: (conversationId?: string) => Promise<string | undefined>
		onOpenPreview?: () => void
		individualStepTests?: boolean
		job?: Job
		suspendStatus?: StateStore<Record<string, { job: Job; nb: number }>>
		onDelete?: (id: string) => void
		graphOverlay?: Snippet
		/** Allow the step-details pane to open as a modal. Whitelabel embeds turn this off
		 *  to keep the classic always-docked pane. */
		modalPanel?: boolean
	}

	let {
		loading,
		disableStaticInputs = false,
		disableAi = false,
		disableSettings = false,
		disabledFlowInputs = false,
		smallErrorHandler = false,
		showJobStatus = false,
		newFlow = false,
		savedFlow = undefined,
		onDeployTrigger = () => {},
		onEditInput = undefined,
		forceTestTab,
		highlightArg,
		localModuleStates = {},
		testModuleStates = undefined,
		showFlowAiButton,
		sessionOpen,
		isOwner,
		onTestFlow,
		onOpenPreview,
		individualStepTests = false,
		job,
		suspendStatus,
		onDelete,
		graphOverlay,
		modalPanel = true
	}: Props = $props()

	const testSession = getFlowTestSession()
	// What the side panel shows, for it to fade in each new one. The settings switch their own tabs
	// inside one page.
	const panelPage = $derived.by(() => {
		const id = selectionManager.getSelectedId()
		const page =
			selectionManager.selectedIds.length > 1
				? 'selection'
				: id?.startsWith('settings')
					? 'settings'
					: id
		return testSession?.viewing ? `${testSession.job?.id}:${page}` : page
	})
	let historyPinned = $state(false)
	let historyPane = $state<HTMLDivElement>()
	let historyOverlay = $state<HTMLDivElement>()
	let historyHost = $state<HTMLDivElement>()
	let fallbackHistory = $state<HTMLDivElement>()

	let flowModuleSchemaMap: FlowModuleSchemaMap | undefined = $state()

	// 'docked' = normal split pane; 'modal' = graph full-width, panel in a modal. The controller
	// resolves it from the user's Auto/Attached/Detached preference and the width measured below.
	const panelController = useFlowPanelMode({
		enabled: () => modalPanel,
		breakpoint: testSession ? 820 : undefined
	})
	const panelMode = $derived(panelController.mode)
	let panelModalOpen = $state(false)
	const singlePane = $derived(!!testSession && panelMode === 'modal')
	const welcome = $derived(start?.welcome() ?? false)
	// Only the empty new-flow screen hides the panel. A flow with steps keeps it docked even with
	// nothing selected: opening it on the first click would resize and move the graph.
	const fullCanvas = $derived(welcome)
	let details = $state(
		untrack(
			() =>
				(newFlow && !sessionScopedManager && !welcome && !flowStore.val.value.modules?.length) ||
				selectionManager.getSelectedId() !== FLOW_OVERVIEW_ID
		)
	)
	let detailWidth = $state(0)
	let editorWidth = $state(0)
	const wide = $derived(
		!!testSession &&
			collectFlowNodes(flowStore.val.value).some(
				({ module: { value } }) =>
					(value.type === 'branchone' && value.branches.length >= 2) ||
					(value.type === 'branchall' && value.branches.length >= 3)
			)
	)
	let manualGraphSize = $state<number>()
	const graphSize = $derived.by(() => {
		if (!testSession) return panelMode === 'docked' ? 50 : 100
		if (manualGraphSize) return manualGraphSize
		if (!editorWidth) return 50
		const target = Math.min(wide ? 860 : 636, editorWidth - 440)
		return Math.max(50, Math.min(63, (100 * target) / editorWidth))
	})
	function toggleHistory() {
		historyPinned = !historyPinned
		if (historyPinned) details = true
	}

	// Owned by FlowBuilder: this component is inside a `{#key}` that rebuilds it on a reload,
	// and the crossing count belongs to the editing session rather than to one mount.
	const placementTelemetry = useFlowPanelPlacementTelemetry()
	$effect(() => {
		placementTelemetry.observe(panelController.preference, panelMode, panelController.measured)
	})

	// Auto can move the panel back into the pane under a modal that is open — leaving it
	// open would keep an overlay registered for a modal nothing renders, swallowing Escape.
	$effect(() => {
		if (panelMode === 'docked' && untrack(() => panelModalOpen)) {
			panelModalOpen = false
		}
	})

	let panelDisposable: Disposable | undefined = $state(undefined)
	// Disposable joins the stack through its methods, not by watching `open` — same sync
	// as Drawer and Modal, so setting `panelModalOpen` anywhere still registers the overlay.
	$effect(() => {
		panelModalOpen
		untrack(() => {
			panelModalOpen ? panelDisposable?.openDrawer() : panelDisposable?.closeDrawer()
		})
	})

	const overlayHost = getOverlayHost()
	const modalHost = $derived(overlayHost?.el())

	// When the graph pane is narrow, fall back to a top-centered overlay so the
	// preview buttons don't overlap the rightmost node ports (matches the dev
	// page layout).
	let graphPaneWidth = $state(0)
	const compactGraphOverlay = $derived(graphPaneWidth > 0 && graphPaneWidth < 800)

	export function isNodeVisible(nodeId: string): boolean {
		return flowModuleSchemaMap?.isNodeVisible(nodeId) ?? false
	}

	export function placeNote() {
		start?.openEditor()
		details = false
		flowModuleSchemaMap?.toggleNoteMode()
	}

	export function enableNotes(): void {
		flowModuleSchemaMap?.enableNotes?.()
	}

	const flowPropPickerConfig = writable<FlowPropPickerConfig | undefined>(undefined)
	// Closing the modal unmounts the panel that started a graph connect, but the config
	// outlives it — a later pick would run a closure over a step nobody is editing.
	$effect(() => {
		if (!panelModalOpen) {
			flowPropPickerConfig.set(undefined)
		}
	})

	setContext<PropPickerContext>('PropPickerContext', {
		flowPropPickerConfig,
		pickablePropertiesFiltered: writable<PickableProperties | undefined>(undefined),
		// The agent editor is a dialog over the same graph, so a connect started inside it has the
		// same closure hazard as one started from the modal panel. Only this flow's own, on the same
		// rule the mount below claims one by: a session keeps every visited tab alive, and a target
		// belonging to another of them is not a dialog over this graph.
		inModalPanel: () => {
			if (panelMode === 'modal') return true
			const t = agentEditorTarget()
			return (
				t !== undefined &&
				t.host?.flowPath === get(pathStore) &&
				targetWorkspace(t) === editorWorkspace
			)
		}
	})

	// The panel's chrome lives inline in its card header (no dedicated row); panels without
	// a card header get FlowEditor's fallback strip instead, driven by the claim count.
	let detachClaims = $state(0)
	setContext<FlowPanelDetachContext>('flowPanelDetach', {
		claim: (host) => {
			detachClaims++
			if (host) historyHost = host
			return () => {
				detachClaims--
				if (historyHost === host) historyHost = undefined
			}
		},
		modalOpen: () => modalPanel && panelMode === 'modal' && panelModalOpen,
		close: () => {
			if (singlePane) details = false
			else panelModalOpen = false
		},
		enabled: () => modalPanel,
		preference: () => panelController.preference,
		setPreference: (preference) => {
			// Picking the row that is already active is not a move, and counting it would
			// report a placement being forced that the panel was already in.
			if (preference === panelController.preference) return
			// Moving the panel must not lose what it was showing: docked, it is always on
			// screen, so the modal it becomes has to open on arrival. The reverse is handled
			// by the effect above, which closes a modal that is no longer rendered.
			const wasVisible = panelMode === 'docked' || panelModalOpen
			placementTelemetry.forced(preference, panelMode)
			panelController.preference = preference
			if (testSession) details = wasVisible
			else panelModalOpen = panelController.mode === 'modal' && wasVisible
		}
	})

	// A session's flow test runs in the editor its draft is open in.
	$effect(() => {
		if (disableAi) return
		return aiChatManager.registerFlowEditor({
			getStoragePath: () => editorStoragePath?.(),
			testFlow: async (args, conversationId) => {
				if (args) previewArgs.val = args
				try {
					return await onTestFlow?.(conversationId ?? chatMemoryId(flowStore.val.value))
				} catch (e) {
					// The flow chat is still answering in that conversation, and the server takes one
					// turn at a time. Said plainly here: the raw refusal names a job the model has
					// no use for.
					if (e instanceof ApiError && e.status === 409) {
						throw new Error(
							'That chat is still answering an earlier message; wait for it to finish before testing again.'
						)
					}
					throw e
				}
			}
		})
	})

	async function generateStep({ detail }: CustomEvent<{ moduleId: string; instructions: string }>) {
		const seedPrompt = stepInstructionsPrompt(detail.moduleId, detail.instructions)
		// The draft autosave and the session's flow context both pick up the
		// inserted step through effects. Let them run before flushing or sending.
		await tick()
		if (sessionScopedManager) {
			sessionScopedManager.sendOrQueue(seedPrompt)
			return
		}
		if (!sessionOpen) return
		try {
			await openSourceInSession(sessionOpen, {
				previewParams: { selected: detail.moduleId },
				seedPrompt,
				autoSend: true
			})
		} catch (e) {
			sendUserToast(e instanceof Error ? e.message : String(e), true)
		}
	}

	// Name the step and draft explicitly. A session can send its first message before
	// the preview registers the active draft and chat has no implicit current step.
	function stepInstructionsPrompt(moduleId: string, instructions: string): string {
		const target = sessionOpen?.target
		const flow =
			target?.kind === 'flow' ? `flow draft \`${target.path}\`` : 'the flow open in the editor'
		return `Write the code for step \`${moduleId}\` of ${flow}.\n\n${instructions}`
	}

	onMount(() => {
		const unsubscribe = selectionManager.onSelectIntent((id, opts) => {
			if (id !== FLOW_OVERVIEW_ID) start?.openEditor()
			if (opts?.openPanel === false || selectionManager.mode === 'rect-select') return
			if (testSession) details = true
			else if (panelMode === 'modal') panelModalOpen = true
		})
		return unsubscribe
	})

	// The docked scroller outlives the selection, so without this a step opens at the scroll
	// position of the one selected before it.
	function scrollToTopOnSelect(node: HTMLElement) {
		selectionManager.getSelectedId()
		node.scrollTop = 0
	}
</script>

{#snippet panelBody()}
	<TabFade key={panelPage} exclusive class="h-full">
		<FlowEditorPanel
			on:generateStep={generateStep}
			{disabledFlowInputs}
			{newFlow}
			{savedFlow}
			enableAi={!disableAi}
			on:applyArgs
			{onDeployTrigger}
			{forceTestTab}
			{highlightArg}
			{onTestFlow}
			{job}
			{isOwner}
			{suspendStatus}
			onOpenDetails={onOpenPreview}
			{flowModuleSchemaMap}
		/>
	</TabFade>
{/snippet}

<div
	bind:clientWidth={
		null,
		(w) => {
			editorWidth = w ?? 0
			panelController.measure(w)
		}
	}
	id="flow-editor"
	class="relative flex h-full flex-col overflow-hidden border-t"
>
	{#if singlePane && !welcome}
		<div
			class="flex shrink-0 flex-wrap items-center justify-between gap-1 border-b bg-surface px-2 py-1"
		>
			<ToggleButtonGroup
				noWFull
				ariaLabel="Editor view"
				bind:selected={
					() => (details ? 'details' : 'graph'), (value) => (details = value === 'details')
				}
			>
				{#snippet children({ item })}
					<ToggleButton
						value="graph"
						label="Graph"
						size="sm"
						class={editorWidth < 420 ? 'px-1.5' : ''}
						{item}
					/>
					<ToggleButton
						value="details"
						label="Details"
						size="sm"
						class={editorWidth < 420 ? 'px-1.5' : ''}
						{item}
					/>
				{/snippet}
			</ToggleButtonGroup>
			<ViewedRunBar />
			<div class="ml-auto flex flex-wrap items-center justify-end gap-1">
				<FlowRunHistory
					{historyPane}
					overlayHost={historyOverlay}
					compact={editorWidth < 535}
					onTogglePanel={toggleHistory}
				/>
				{@render graphOverlay?.()}
			</div>
		</div>
		<FlowRunBars />
	{/if}
	<div
		class="relative min-h-0 flex-1"
		class:single={singlePane || fullCanvas}
		class:details={!fullCanvas && details}
	>
		<Splitpanes
			class={testSession ? 'session-splitter' : ''}
			on:resize={(event) => (manualGraphSize = event.detail[0]?.size)}
		>
			<Pane size={graphSize} minSize={15} class="flow-graph h-full relative z-0">
				<div
					inert={!welcome && singlePane && details}
					bind:clientWidth={graphPaneWidth}
					class="relative flex h-full flex-col bg-surface-secondary"
					class:welcome
					class:overflow-auto={welcome}
					class:overflow-hidden={!welcome}
				>
					{#if loading}
						<div class="p-2 pt-10">
							{#each new Array(6) as _}
								<Skeleton layout={[[2], 1.5]} />
							{/each}
						</div>
					{:else if flowStore.val.value.modules}
						{#if welcome && start}
							<FlowStart {start} {disabledFlowInputs} {newFlow} />
						{/if}
						<div class={['relative', welcome ? 'mb-auto h-72 shrink-0' : 'min-h-0 flex-1']}>
							{#if graphOverlay && !testSession && !singlePane && !welcome}
								<div
									class="absolute z-30 flex gap-2 {compactGraphOverlay
										? 'top-14 left-1/2 -translate-x-1/2'
										: 'top-2 right-2'}"
								>
									{@render graphOverlay?.()}
								</div>
							{:else if testSession && !singlePane && !welcome}
								<!-- One row, so the run's label and Test flow wrap rather than overlap on a
								     narrow graph. -->
								<div
									class="pointer-events-none absolute inset-x-2 top-2 z-30 flex flex-wrap items-start justify-end gap-2 [&>*]:pointer-events-auto"
								>
									<div class="mr-auto min-w-0"><ViewedRunBar /></div>
									{@render graphOverlay?.()}
								</div>
							{/if}
							<FlowModuleSchemaMap
								bind:this={flowModuleSchemaMap}
								controlsPosition={testSession || compactGraphOverlay ? 'bottom' : 'top'}
								{disableStaticInputs}
								{disableAi}
								{disableSettings}
								{smallErrorHandler}
								{newFlow}
								{showJobStatus}
								on:reload
								on:generateStep={generateStep}
								{onEditInput}
								{localModuleStates}
								{testModuleStates}
								{showFlowAiButton}
								{sessionOpen}
								{isOwner}
								{individualStepTests}
								flowJob={job}
								{suspendStatus}
								{onDelete}
							/>
							<!-- Over the editor's graph rather than in its place: the step tests its
							     nodes run must go on. -->
							{#if testSession?.viewing}
								<div class="absolute inset-0 z-20">
									<ViewedRunGraph workspace={editorWorkspace} />
								</div>
							{/if}
						</div>
					{/if}
				</div>
			</Pane>
			{#if panelMode === 'docked' || testSession}
				<!-- The wrapper around the panel body scrolls, not the pane: scrolling the pane would
			     carry the placement strip away. A panel with its own scrolling must fill the wrapper
			     exactly, or a second scrollbar appears. `!` because splitpanes' own `overflow: auto`
			     rule has equal specificity and wins on cascade order. -->
				<Pane
					class="flow-details relative z-10 !overflow-hidden"
					size={100 - graphSize}
					minSize={20}
				>
					<div
						class="h-full bg-surface"
						bind:clientWidth={detailWidth}
						inert={fullCanvas || (singlePane && !details)}
					>
						{#if loading}
							<div class="w-full h-full">
								<div class="block m-auto pt-40 w-10">
									<WindmillIcon height="40px" width="40px" spin="fast" />
								</div>
							</div>
						{:else if !welcome}
							<Splitpanes horizontal={detailWidth > 0 && detailWidth < 550}>
								<Pane class="!overflow-hidden" minSize={50}>
									<div class="flex h-full flex-col">
										{#if testSession}
											{#if !singlePane}<FlowRunBars />{/if}
											<div
												class="flex shrink-0 items-center gap-1 px-4 py-2"
												class:hidden={!!historyHost}
											>
												{#if !historyHost}
													<FlowPanelBreadcrumb />
													<span class="mr-auto text-sm font-semibold text-emphasis">Flow</span>
												{/if}
												<div bind:this={fallbackHistory}></div>
											</div>
											{#if !singlePane}
												<FlowRunHistory
													{historyPane}
													overlayHost={historyOverlay}
													triggerHost={historyHost ?? fallbackHistory}
													compact={detailWidth < 480}
													onTogglePanel={toggleHistory}
												/>
											{/if}
										{/if}
										<!-- Fallback for panels without a card header hosting the placement
								     picker: a slim strip so moving the panel stays reachable. Toggled
								     around a stable panelBody — re-parenting it would re-mount
								     the claiming header and loop. -->
										{#if modalPanel && !testSession && detachClaims === 0}
											<div class="flex items-center justify-end border-b px-1">
												<FlowPanelPlacementPicker variant="header" />
											</div>
										{/if}
										<div class="min-h-0 flex-1 overflow-auto" {@attach scrollToTopOnSelect}>
											{@render panelBody()}
										</div>
									</div>
								</Pane>
								{#if testSession && historyPinned}
									<Pane
										class="!overflow-hidden"
										bind:size={testSession.runsPaneSize}
										minSize={25}
										maxSize={50}
									>
										<div class="h-full" bind:this={historyPane}></div>
									</Pane>
								{/if}
							</Splitpanes>
						{/if}
					</div>
				</Pane>
			{/if}
		</Splitpanes>
		{#if testSession}
			<!-- `overflow-clip` rather than hidden: the closed run history waits past the right edge,
			     and a scroll container here would let scrollIntoView bring it in. -->
			<div
				class="pointer-events-none absolute inset-0 z-40 overflow-clip"
				bind:this={historyOverlay}
			></div>
		{/if}
	</div>
</div>

<!-- Portalled out of `#flow-editor` so the modal covers the chrome around the editor
     (sidebar, top bar) rather than only the editor's own box. A host that embeds the
     editor in its own box provides an anchor element instead, keeping the modal inside
     it — one flow editor's modal must never cover a sibling's tab. -->
<!-- Disposable owns the overlay stack: it takes a place while open, arbitrates Escape against
     whatever else is open in this pane, and stays quiet while the pane is hidden. -->
<Disposable bind:open={panelModalOpen} bind:this={panelDisposable}>
	{#snippet children({ zIndex })}
		{#if panelMode === 'modal' && panelModalOpen}
			<Portal target={modalHost ?? 'body'} class="contents">
				<!-- svelte-ignore a11y_click_events_have_key_events -->
				<!-- svelte-ignore a11y_no_static_element_interactions -->
				<div
					class="{modalHost ? 'absolute' : 'fixed'} inset-0 flex justify-center px-2 py-6"
					style="z-index: {zIndex}"
					role="dialog"
				>
					<div class="absolute inset-0 bg-black/20" onclick={() => (panelModalOpen = false)}></div>
					<div
						class="relative flex w-full max-w-4xl flex-col overflow-hidden rounded-md border bg-surface shadow-xl"
					>
						<!-- Same fallback as the docked strip: a panel whose body has a card header
						     hosts the id, placement and close inline, so this bar would double it. -->
						{#if detachClaims === 0}
							<div class="flex items-center justify-end gap-2 border-b px-2 py-1">
								<div class="flex items-center gap-0.5">
									<FlowPanelPlacementPicker variant="header" />
									<Button
										size="xs2"
										variant="subtle"
										iconOnly
										startIcon={{ icon: X }}
										title="Close"
										on:click={() => (panelModalOpen = false)}
									/>
								</div>
							</div>
						{/if}
						<div class="min-h-0 flex-1 overflow-auto">
							{@render panelBody()}
						</div>
					</div>
				</div>
			</Portal>
		{/if}
	{/snippet}
</Disposable>

<!-- Mounted here rather than in the panel, which is keyed on the selection and would take the
     dialog down with it the moment the graph selection moved. Claims only agents opened from this
     flow: a session keeps every visited tab alive, and each would otherwise build its own editor
     over the same draft. -->
<AgentEditorModal
	enableAi={!disableAi}
	owns={(t) => t.host?.flowPath === $pathStore && targetWorkspace(t) === editorWorkspace}
	onRenamed={(from, to) => repointLinkedAgent(flowStore.val.value, from, to)}
/>

<style>
	.welcome :global(.wm-flow-controls) {
		display: none;
	}

	/* Keep the editor mounted while switching panes so code, field edits and pan survive. */
	.single > :global(.splitpanes > .splitpanes__splitter) {
		display: none;
	}
	.single > :global(.splitpanes > .flow-graph),
	.single > :global(.splitpanes > .flow-details) {
		position: absolute;
		inset: 0;
		width: 100% !important;
	}
	.single.details > :global(.splitpanes > .flow-graph),
	.single:not(.details) > :global(.splitpanes > .flow-details) {
		visibility: hidden;
	}
</style>
