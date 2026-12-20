<script lang="ts">
	import { overlayHostActive } from '$lib/components/common/overlayHost.svelte'
	import GraphZoomControls from './GraphZoomControls.svelte'
	import FlowPanelPlacementPicker from '$lib/components/flows/common/FlowPanelPlacementPicker.svelte'
	import { overlayStack } from '$lib/components/common/overlayHost.svelte'
	import { FlowService, type FlowModule, type FlowNote, type Job, type OpenFlow } from '../../gen'
	import { findStepPath, parseExpandedSubflowId } from '$lib/components/restartFromStepPath'
	import { expandedSubflowParentId } from '../flows/expandedSubflowStep'
	import { sendUserToast } from '$lib/utils'
	import { AI_TOOL_NODE_TYPES, NODE, type GraphModuleState } from '.'
	import { isTriggerStep } from '$lib/components/flows/flowStepSettings'
	import { getContext, onDestroy, onMount, tick, untrack, type Snippet } from 'svelte'
	import { createFlowDiffManager } from '../flows/flowDiffManager.svelte'

	import { get, writable, type Writable } from 'svelte/store'
	import '@xyflow/svelte/dist/base.css'
	import {
		SvelteFlow,
		type Node,
		type Edge,
		ConnectionLineType,
		Controls,
		ControlButton,
		SvelteFlowProvider,
		type Viewport,
		SelectionMode
	} from '@xyflow/svelte'
	import {
		expandedSubflowOf,
		expandedSubflowGroup,
		graphBuilder,
		type ExpandedSubflow,
		type InlineScript,
		type InsertKind,
		type NodeLayout,
		type OnSelectedIteration,
		type SimplifiableFlow
	} from './graphBuilder.svelte'
	import ModuleNode from './renderers/nodes/ModuleNode.svelte'
	import FailureModuleNode from './renderers/nodes/FailureModuleNode.svelte'
	import InputNode from './renderers/nodes/InputNode.svelte'
	import BranchAllStart from './renderers/nodes/BranchAllStart.svelte'
	import BranchAllEndNode from './renderers/nodes/BranchAllEndNode.svelte'
	import ForLoopEndNode from './renderers/nodes/ForLoopEndNode.svelte'
	import ForLoopStartNode from './renderers/nodes/ForLoopStartNode.svelte'
	import ResultNode from './renderers/nodes/ResultNode.svelte'
	import BaseEdge from './renderers/edges/BaseEdge.svelte'
	import EmptyEdge from './renderers/edges/EmptyEdge.svelte'
	import {
		Expand,
		MousePointer,
		Hand,
		Move,
		Copy,
		Trash2,
		Group,
		X,
		Workflow,
		ListTree,
		Eye,
		EyeOff
	} from 'lucide-svelte'
	import FlowOutline from './FlowOutline.svelte'
	import { outlineStructure } from './flowOutline'
	import Toggle from '../Toggle.svelte'
	import DataflowEdge from './renderers/edges/DataflowEdge.svelte'
	import { encodeState, readFieldsRecursively, getModifierKey, isMac, type Item } from '$lib/utils'
	import BranchOneStart from './renderers/nodes/BranchOneStart.svelte'
	import NoBranchNode from './renderers/nodes/NoBranchNode.svelte'
	import HiddenBaseEdge from './renderers/edges/HiddenBaseEdge.svelte'
	import TriggersNode from './renderers/nodes/TriggersNode.svelte'
	import { Alert, Drawer } from '../common'
	import Button from '../common/button/Button.svelte'
	import BranchOneEndNode from './renderers/nodes/branchOneEndNode.svelte'
	import type { TriggerContext } from '../triggers'
	import SubflowBound from './renderers/nodes/SubflowBound.svelte'
	import DiffDrawer from '../DiffDrawer.svelte'
	import ViewportResizer from './ViewportResizer.svelte'
	import ViewportSynchronizer from './ViewportSynchronizer.svelte'
	import type { FlowGraphAssetContext } from '../flows/types'
	import AiToolNode, { computeAIToolNodes } from './renderers/nodes/AIToolNode.svelte'
	import {
		linkedAgentToolsForScope,
		linkedAgentToolsVersion,
		linkedToolsScope,
		releaseLinkedToolsScope,
		retainLinkedToolsScope
	} from '$lib/components/flows/linkedAgentToolsStore.svelte'
	import NewAiToolNode from './renderers/nodes/NewAIToolNode.svelte'
	import NoteNode from './renderers/nodes/NoteNode.svelte'
	import CollapsedGroupNode from './renderers/nodes/CollapsedGroupNode.svelte'
	import GroupHeadNode from './renderers/nodes/GroupHeadNode.svelte'
	import GroupEndNode from './renderers/nodes/GroupEndNode.svelte'
	import NoteTool from './NoteTool.svelte'
	import SelectionBoundingBox from './SelectionBoundingBox.svelte'
	import GraphSectionZoom from './GraphSectionZoom.svelte'
	import GroupOverlay from './GroupOverlay.svelte'
	import SubflowOverlay from './SubflowOverlay.svelte'
	import {
		GroupDisplayState,
		getGroupEditorContext,
		groupKey,
		type FlowGroup
	} from './groupEditor.svelte'
	import { buildStructureTree, computeGroupDepths, type FlowStructureNode } from './flowStructure'
	import { stateSnapshot } from '$lib/svelte5Utils.svelte'
	import { computeGroupModuleIds } from './groupDetectionUtils'
	import { getAllModules } from '../flows/flowExplorer'
	import SelectionTool from './SelectionTool.svelte'
	import PaneContextMenu from './PaneContextMenu.svelte'
	import {
		FLOW_OVERVIEW_ID,
		FLOW_POPUP_SELECTOR,
		SelectionManager,
		isFlowLevelPanelTarget
	} from './selectionUtils.svelte'
	import { ChangeTracker } from '$lib/svelte5Utils.svelte'
	import { NoteManager } from './noteManager.svelte'
	import type { MoveManager } from './moveManager.svelte'
	import DragCoordinator from './DragCoordinator.svelte'
	import { jobToGraphModuleState, type ModulesTestStates } from '../modulesTest.svelte'
	import { compoundLayout, LOOP_INDENT } from './compoundLayout'
	import { deepEqual } from 'fast-equals'
	import type { AssetWithAltAccessType } from '../assets/lib'
	import { computeNodeExtraSpace } from './nodeExtraSpace'
	import type { ModuleActionInfo } from '$lib/components/flows/flowDiff'
	import { setGraphContext } from './graphContext'
	import { setFlowRunStatusContext } from './flowRunStatus.svelte'
	import { getFlowTestSession } from '../flows/testing/flowTestSession.svelte'
	import { computeNoteNodes } from './noteUtils.svelte'
	import { Tooltip } from '../meltComponents'
	import { getNoteEditorContext } from './noteEditor.svelte'
	import {
		resolveSelectedModuleIds,
		locateModules,
		areContiguousSiblings
	} from '../flows/multiSelectUtils'
	import { useOperatingWorkspace } from '$lib/components/operatingWorkspace.svelte'

	const operatingWorkspace = useOperatingWorkspace()

	let useDataflow: Writable<boolean | undefined> = writable<boolean | undefined>(false)
	let showAssets: Writable<boolean | undefined> = writable<boolean | undefined>(true)
	let showNotes = $state(true)
	let showStepIds = $state(false)
	let showInsertButtons = $state(false)

	const triggerContext = getContext<TriggerContext>('TriggerContext')
	const overlays = overlayStack()

	// Create diffManager instance for this FlowGraphV2
	const diffManager = createFlowDiffManager()

	let fullWidth = 0
	let width = $state(0)

	let simplifiableFlow: SimplifiableFlow | undefined = $state(undefined)

	interface Props {
		success?: boolean | undefined
		modules?: FlowModule[] | undefined
		groupedModules?: FlowStructureNode[]
		groupError?: unknown
		failureModule?: FlowModule | undefined
		preprocessorModule?: FlowModule | undefined
		minHeight?: number
		maxHeight?: number | undefined
		notSelectable?: boolean
		flowModuleStates?: Record<string, GraphModuleState> | undefined
		keptSteps?: ReadonlySet<string>
		testModuleStates?: ModulesTestStates
		moduleActions?: Record<string, ModuleActionInfo>
		selectionManager?: SelectionManager
		path?: string | undefined
		// Flow path for the linked-agent tools bucket. Separate from `path` because that one also
		// drives the Trigger node, which read-only viewers must not render.
		linkedToolsPath?: string | undefined
		newFlow?: boolean
		insertable?: boolean
		earlyStop?: boolean
		cache?: boolean
		scroll?: boolean
		moveManager?: MoveManager
		// Download: display a top level button to open the graph in a new tab
		download?: boolean
		fullSize?: boolean
		disableAi?: boolean
		triggerNode?: boolean
		/** The input names the start node lists, where the graph is shown without its editor. */
		inputNames?: string[]
		workspace?: string
		editMode?: boolean
		allowSimplifiedPoll?: boolean
		expandedSubflows?: Record<string, ExpandedSubflow>
		isOwner?: boolean
		isRunning?: boolean
		individualStepTests?: boolean
		flowJob?: Job | undefined
		/** The run being inspected, observed independently of the layout so polling preserves the viewport. */
		inspectedJob?: Job
		/** Draws and frames the steps as the flow editor does, as on the flow's page. */
		compact?: boolean
		/** The run the graph shows has finished, so a step without a state never ran. */
		runDone?: boolean
		showJobStatus?: boolean
		suspendStatus?: Record<string, { job: Job; nb: number }>
		noteMode?: boolean
		notes?: FlowNote[]
		groups?: FlowGroup[]
		groupDisplayState?: GroupDisplayState
		chatInputEnabled?: boolean
		multiSelectEnabled?: boolean
		onDeleteMultiple?: (ids: string[]) => void
		onDuplicateMultiple?: (ids: string[]) => void
		onMoveMultiple?: (ids: string[]) => void
		movingIds?: string[]
		onDelete?: (id: string) => void
		/** Forget the run state of a node that only mirrors a run (the error handler marker), so it
		 * stops being rendered. Must not touch the flow itself. */
		onDismissRunNode?: (id: string) => void
		onInsert?: (detail: {
			sourceId?: string
			targetId?: string
			branch?: { rootId: string; branch: number }
			index: number
			detail: string
			isPreprocessor?: boolean
			agentId?: string
			inlineScript?: InlineScript
			script?: { path: string; summary: string; hash: string | undefined }
			flow?: { path: string; summary: string }
			/** Saved `ai_agent` resource the inserted agent step links to, for `kind: 'aiagent'`. */
			agentPath?: string
			kind: InsertKind | 'failure'
			expandGroup?: { groupId: string; position: 'top' | 'bottom' }
		}) => Promise<void>
		onNewBranch?: (id: string) => Promise<void>
		onSelect?: (id: string | FlowModule) => void
		onDeleteBranch?: (detail: { id: string; index: number }) => Promise<void>
		onChangeId?: (detail: { id: string; newId: string; deps: Record<string, string[]> }) => void
		onMove?: (id: string) => void
		onDuplicate?: (id: string) => void
		onUpdateMock?: (detail: { mock: FlowModule['mock']; id: string }) => void
		onTestUpTo?: ((id: string) => void) | undefined
		onSelectedIteration?: OnSelectedIteration
		onEditInput?: (moduleId: string, key: string) => void
		onTestFlow?: () => void
		onCancelTestFlow?: () => void
		onOpenPreview?: () => void
		onHideJobStatus?: () => void
		flowHasChanged?: boolean
		exitNoteMode?: () => void
		onNotePositionUpdate?: (noteId: string, position: { x: number; y: number }) => void
		// Viewport synchronization props (for diff viewer)
		sharedViewport?: Viewport
		onViewportChange?: (viewport: Viewport, isUserInitiated: boolean) => void
		leftHeader?: Snippet
		// Diff mode props
		diffBeforeFlow?: OpenFlow
		currentInputSchema?: Record<string, any>
		markRemovedAsShadowed?: boolean
		controlsPosition?: 'top' | 'bottom'
		outerDivClass?: string
		/** Draws the canvas hatched: the flow on screen cannot be edited here. */
		readOnlyCanvas?: boolean
		/** Frame the whole graph when it appears, for a canvas capped below the graph's height. */
		fitOnLoad?: boolean
		/** Fires when the computed graph height changes. Diff views can use
		 * this to equalize heights of side-by-side graphs. */
		onHeight?: (height: number) => void
	}

	let {
		onInsert = undefined,
		onDelete = undefined,
		onDismissRunNode = undefined,
		onMove = undefined,
		onDuplicate = undefined,
		onDeleteBranch = undefined,
		onNewBranch = undefined,
		onSelect = undefined,
		onChangeId = undefined,
		onUpdateMock = undefined,
		onSelectedIteration = undefined,
		success = undefined,
		modules = [],
		groupedModules: groupedModulesProp = undefined,
		groupError = undefined,
		failureModule = undefined,
		preprocessorModule = undefined,
		minHeight = 0,
		maxHeight = undefined,
		notSelectable = false,
		flowModuleStates = undefined,
		keptSteps,
		testModuleStates = undefined,
		moduleActions = undefined,
		selectionManager: selectionManagerProp = undefined,
		path = undefined,
		linkedToolsPath = undefined,
		newFlow = false,
		insertable = false,
		earlyStop = false,
		cache = false,
		scroll = false,
		moveManager = undefined,
		download = false,
		fullSize = false,
		disableAi = false,
		triggerNode = false,
		inputNames = undefined,
		workspace = $operatingWorkspace ?? 'NO_WORKSPACE',
		editMode = false,
		allowSimplifiedPoll = true,
		expandedSubflows = $bindable({}),
		onTestUpTo = undefined,
		onEditInput = undefined,
		isOwner = false,
		onTestFlow = undefined,
		isRunning = false,
		onCancelTestFlow = undefined,
		onOpenPreview = undefined,
		onHideJobStatus = undefined,
		individualStepTests = false,
		flowJob = undefined,
		inspectedJob = undefined,
		compact = false,
		runDone = false,
		showJobStatus = false,
		suspendStatus = {},
		flowHasChanged = false,
		noteMode = false,
		notes = undefined,
		groups = undefined,
		groupDisplayState: groupDisplayStateProp = undefined,
		exitNoteMode = undefined,
		onNotePositionUpdate = undefined,
		chatInputEnabled = false,
		sharedViewport = undefined,
		onViewportChange = undefined,
		leftHeader = undefined,
		diffBeforeFlow = undefined,
		currentInputSchema = undefined,
		markRemovedAsShadowed = false,
		multiSelectEnabled = false,
		onDeleteMultiple = undefined,
		onDuplicateMultiple = undefined,
		onMoveMultiple = undefined,
		movingIds = undefined,
		controlsPosition = 'top',
		outerDivClass = '',
		readOnlyCanvas = false,
		fitOnLoad = false,
		onHeight = undefined
	}: Props = $props()

	// Hold the scope this graph draws from while it is mounted: the store's cap must never drop a
	// bucket that something on screen is reading, and nothing would refetch it afterwards.
	$effect(() => {
		const scope = linkedToolsScope(workspace, linkedToolsPath ?? path)
		retainLinkedToolsScope(scope)
		return () => releaseLinkedToolsScope(scope)
	})

	// Initialize note manager with fine-grained reactivity
	const noteManager = new NoteManager(
		() => notes ?? [],
		(newNodes) => {
			nodes = newNodes
		},
		() => nodes
	)

	const groupDisplayState =
		untrack(() => groupDisplayStateProp) ?? new GroupDisplayState(() => groups ?? [])

	// Runtime text height tracking for notes (not stored in FlowNote)
	let noteTextHeights = $state<Record<string, number>>({})

	// Reference to pane context menu component
	let paneContextMenu: PaneContextMenu | undefined = $state(undefined)
	let flowContainer: HTMLDivElement | undefined = $state(undefined)

	let hoveredNodeId: string | undefined = $state(undefined)

	// Selection manager - create one if not provided
	let selectionManager = untrack(() => selectionManagerProp) || new SelectionManager()
	const selectedId = $derived(selectionManager.getSelectedId())

	const noteEditorContext = getNoteEditorContext()

	// Function to calculate extra gap needed for notes below the lowest flow nodes
	function calculateNoteGap(notes: FlowNote[] | undefined): number {
		if (!notes || notes.length === 0) {
			return 0
		}
		let maxNoteBelowGap = 0

		notes.forEach((note) => {
			if (note.position?.y && note.position.y < 0) {
				maxNoteBelowGap = Math.max(maxNoteBelowGap, -note.position.y)
			}
		})

		return maxNoteBelowGap
	}

	// Calculate note gap based on current nodes and notes
	// The start node grows upwards when it lists inputs under how the flow starts, and the editor
	// keeps room above it for the preprocessor control.
	const topPadding = untrack(() => (!editMode ? (triggerNode ? 56 : 24) : newFlow ? 68 : 100))
	const yOffset = calculateNoteGap(untrack(() => notes)) + topPadding

	const graphId = $props.id()
	const stepLabelId = (id: string) => `${graphId}-step-${encodeURIComponent(id)}`
	const nodeHelp = 'Press Enter or Space to select. Press Escape to clear the selection.'

	const testSession = getFlowTestSession()
	const inspectingRun = $derived(!!inspectedJob)
	let previewFor = $state<string>()
	const previewKey = $derived(inspectedJob?.id ?? 'editor')
	const previewValues = $derived(previewFor === previewKey)
	const compactNodes = $derived(inspectingRun || compact || (editMode && !!testSession))

	setGraphContext({
		stepLabelId,
		get compactNodes() {
			return compactNodes
		},
		get runView() {
			return inspectingRun
		},
		get branchWidth() {
			return branchLayout?.columns === 2 ? branchLayout.width : undefined
		},
		get showStepIds() {
			return showStepIds
		},
		get showResultValues() {
			return previewValues && canPreviewResults
		},
		get showInsertButtons() {
			return showInsertButtons
		},
		get wrapStepLabels() {
			return !!branchLayout
		},
		selectionManager: selectionManager,
		useDataflow,
		showAssets,
		noteManager,
		moveManager: untrack(() => moveManager),
		clearFlowSelection,
		yOffset,
		diffManager,
		getFlowNodes: () => currentGraphNodeDeps,
		groupDisplayState
	} as any)

	const flowRunStatus = setFlowRunStatusContext()
	const traceRun = $derived(
		inspectingRun ||
			(editMode &&
				!!testSession?.visibleRunId &&
				showJobStatus &&
				flowJob?.id === testSession.visibleRunId)
	)
	$effect(() => {
		flowRunStatus.flowJob = inspectedJob ?? flowJob
		flowRunStatus.traceRun = traceRun
	})
	$effect(() => {
		flowRunStatus.suspendStatus = suspendStatus
	})
	$effect(() => {
		flowRunStatus.showsRun = flowModuleStates !== undefined
		flowRunStatus.runDone = runDone
		flowRunStatus.stale = editMode ? testSession?.editedSteps?.stale : undefined
		flowRunStatus.keptSteps = editMode ? testSession?.keptSteps : keptSteps
	})
	$effect(() => {
		// Each step's state object is replaced rather than mutated, so reading the top level
		// catches every status change. Walking deeper would subscribe to every step's args and
		// result on the hottest path in the graph.
		Object.values(flowModuleStates ?? {})
		// The loader mutates `flow_status` on the job it already handed us, so subscribing to the
		// test state alone would never see an agent's calls land.
		Object.values(testModuleStates?.states ?? {}).forEach((s) => [
			s.loading,
			s.testJob,
			s.testJob?.['flow_status']?.modules?.[0]?.agent_actions?.length
		])
		untrack(() => {
			// Testing one step is its own small run, and its agent calls arrive on the test job
			// rather than the flow's states. Fold them in so the renderers keep a single source.
			// In the flow editor a step test is the step's newest result, since a flow run clears
			// them when it starts: it replaces the step's state from the run.
			const editor = !!testSession && editMode
			let states = flowModuleStates
			for (const [id, testState] of Object.entries(testModuleStates?.states ?? {})) {
				const tested = jobToGraphModuleState(testState)
				if (!tested || (!editor && !tested.agent_actions)) continue
				states = {
					...(states ?? {}),
					[id]: editor ? tested : { ...(states?.[id] ?? {}), ...tested }
				}
			}
			flowRunStatus.setModuleStates(states)
		})
	})

	if (triggerContext && untrack(() => allowSimplifiedPoll)) {
		if (isSimplifiable(untrack(() => modules))) {
			triggerContext?.simplifiedPoll?.set(true)
		}
		triggerContext?.simplifiedPoll.subscribe((value) => {
			computeSimplifiableFlow(modules ?? [], value ?? false)
		})
	}

	function computeSimplifiableFlow(modules: FlowModule[], simplifiedFlow: boolean) {
		const isSimplif = isSimplifiable(modules)
		simplifiableFlow = isSimplif ? { simplifiedFlow } : undefined
	}

	onDestroy(() => {
		if (isSimplifiable(modules)) {
			triggerContext?.simplifiedPoll?.set(undefined)
		}
		diffManager.setDiffDrawer(undefined)
	})

	function onModulesChange(modules: FlowModule[]) {
		computeSimplifiableFlow(
			modules,
			triggerContext?.simplifiedPoll ? (get(triggerContext.simplifiedPoll) ?? false) : false
		)
	}

	type NodeDep = {
		id: string
		parentIds?: string[]
		subflowHead?: boolean
		data?: { assets?: AssetWithAltAccessType[]; module?: any }
	}
	type NodePos = { position: { x: number; y: number } }
	let lastNodes:
		| [NodeDep[], Map<string, { top: number; bottom: number }> | undefined, (NodeDep & NodePos)[]]
		| undefined = undefined
	let currentGraphNodeDeps: { id: string; parentIds?: string[] }[] = $state([])

	// Keep canCreateGroup in sync for consumers (SelectionBoundingBox, FlowSelectionPanel, etc.)
	const groupEditorCtx = getGroupEditorContext()

	$effect(() => {
		if (!groupEditorCtx) return
		const ids = selectionManager.selectedIds
		groupEditorCtx.canCreateGroup.val =
			ids.length >= 1 && groupEditorCtx.groupEditor.canCreateGroup(ids, currentGraphNodeDeps)
	})

	let lastGroupDimensions: Map<string, { width: number; height: number }> | undefined = undefined

	function layoutNodes(
		nodes: NodeDep[],
		nodeExtraSpace?: Map<string, { top: number; bottom: number; left: number; right: number }>
	): (NodeDep & NodePos)[] {
		let lastResult = lastNodes?.[2]
		if (
			lastResult &&
			deepEqual(nodes, lastNodes?.[0]) &&
			deepEqual(nodeExtraSpace, lastNodes?.[1])
		) {
			console.debug('layoutNodes', 'same nodes')
			return lastResult
		}
		console.debug('layoutNodes', nodes.length)
		let seenId: string[] = []
		for (const n of nodes) {
			if (seenId.includes(n.id)) {
				n.id = n.id + '_dup'
			}
			seenId.push(n.id)
		}

		// Run recursive compound layout with pre-computed extra space
		const layoutResult = compoundLayout(
			nodes,
			{
				nodeWidth: NODE.width,
				nodeHeight: NODE.height,
				gapH: NODE.gap.horizontal,
				gapV: compactNodes && modules.length ? NODE.gap.compactVertical : NODE.gap.vertical
			},
			nodeExtraSpace
		)
		const { positions, bbox } = layoutResult
		lastGroupDimensions = layoutResult.groupDimensions

		const xCenter = (fullSize ? fullWidth : width) / 2 - bbox.width / 2 - (width - fullWidth) / 2

		// Center horizontally
		const newNodes = nodes.map((n) => ({
			id: n.id,
			position: {
				x: (positions.get(n.id)?.x ?? 0) + xCenter - NODE.width / 2,
				y: positions.get(n.id)?.y ?? 0
			}
		}))

		lastNodes = [nodes, nodeExtraSpace, newNodes]
		return newNodes
	}

	let eventHandler = {
		deleteBranch: (detail) => onDeleteBranch?.(detail),
		insert: (detail) => {
			onInsert?.(detail)
		},
		select: (modId, opts) => {
			// AI tools are not selectable by the flow. Selection has to be refactored to be simplier.
			// Flow-level panels reach selection only through here, so they must go through
			// selectId or their intent (and the modal panel) never fires.
			if (
				nodes.find((n) => n.data?.moduleId === modId)?.type === 'aiTool' ||
				isFlowLevelPanelTarget(modId)
			) {
				selectionManager.selectId(modId, opts)
			}
			if (!notSelectable) {
				onSelect?.(modId)
			}
		},
		changeId: (detail) => {
			onChangeId?.(detail)
		},
		delete: (detail) => {
			onDelete?.(detail.id)
		},
		newBranch: (id) => {
			onNewBranch?.(id)
		},
		move: (detail) => {
			onMove?.(detail.id)
		},
		duplicate: (detail) => {
			onDuplicate?.(detail.id)
		},
		selectedIteration: (detail) => {
			onSelectedIteration?.(detail)
		},
		simplifyFlow: (detail) => {
			triggerContext?.simplifiedPoll.set(detail)
		},
		expandSubflow: async (id: string, path: string) => {
			// Reads the subflow's *current* definition, which a share link deliberately does
			// not cover: it authorizes the run's job subtree, not the workspace's flow
			// library. So a share-link viewer (and any anonymous one) is refused here — name
			// that case, but only when the error actually says so.
			let flow: OpenFlow
			try {
				flow = await FlowService.getFlowByPath({ workspace: workspace, path })
			} catch (err) {
				const denied = err?.status === 401 || err?.status === 403
				sendUserToast(
					`Could not expand subflow ${path}: ${
						denied
							? "viewing a subflow's definition requires being logged in with access to it"
							: (err?.body ?? err)
					}`,
					true
				)
				return
			}
			expandedSubflows[id] = expandedSubflowOf(flow)
			expandedSubflows = expandedSubflows
		},
		minimizeSubflow: (id: string) => {
			delete expandedSubflows[id]
			expandedSubflows = expandedSubflows
		},
		expandGroup: (groupId: string) => {
			groupDisplayState.expandGroup(groupId)
		},
		updateMock: (detail) => {
			onUpdateMock?.(detail)
		},
		testUpTo: (id: string) => {
			onTestUpTo?.(id)
		},
		editInput: (moduleId: string, key: string) => {
			onEditInput?.(moduleId, key)
		},
		testFlow: () => {
			onTestFlow?.()
		},
		cancelTestFlow: () => {
			onCancelTestFlow?.()
		},
		openPreview: () => {
			onOpenPreview?.()
		},
		hideJobStatus: () => {
			onHideJobStatus?.()
		},
		dismissRunNode: (id: string) => {
			onDismissRunNode?.(id)
		}
	}

	// Validation: error if both diffBeforeFlow and moduleActions are provided
	$effect(() => {
		if (diffBeforeFlow && moduleActions) {
			throw new Error('Cannot provide both diffBeforeFlow and moduleActions props to FlowGraphV2')
		}
	})

	// Sync props to diffManager
	$effect(() => {
		const currentFlowValue = {
			modules: modules,
			failure_module: failureModule,
			preprocessor_module: preprocessorModule
		}
		diffManager.setCurrentFlow(currentFlowValue)
		diffManager.setCurrentInputSchema(currentInputSchema)

		// Handle diff mode setup
		if (diffBeforeFlow) {
			diffManager.setBeforeFlow(diffBeforeFlow)
			diffManager.setMarkRemovedAsShadowed(markRemovedAsShadowed)
		} else if (moduleActions) {
			// Display-only mode: just set the module actions
			diffManager.setModuleActions(moduleActions)
		}
	})

	// Use diffManager state for rendering
	let effectiveModuleActions = $derived(diffManager.moduleActions)

	// Use merged flow when in diff mode (includes removed modules), otherwise use raw modules
	let effectiveModules = $derived(diffManager.mergedFlow?.modules ?? modules)

	let effectiveFailureModule = $derived(diffManager.mergedFlow?.failure_module ?? failureModule)

	let effectivePreprocessorModule = $derived(
		diffManager.mergedFlow?.preprocessor_module ?? preprocessorModule
	)

	let canUseDiffDrawer = $derived(diffBeforeFlow || moduleActions)

	// Derived state for multi-select operations
	let resolvedModuleIds = $derived(
		resolveSelectedModuleIds(selectionManager.selectedIds, effectiveModules ?? [])
	)
	let canMoveSelected = $derived(
		resolvedModuleIds.length > 0 &&
			areContiguousSiblings(locateModules(resolvedModuleIds, effectiveModules ?? []))
	)

	// Initialize moduleTracker with effectiveModules
	let moduleTracker = $state(new ChangeTracker<FlowModule[]>([]))

	let nodes = $state.raw<Node[]>([])
	let edges = $state.raw<Edge[]>([])

	let height = $state(0)

	/**
	 * A run only changes what the steps display, never the shape of the graph, but every
	 * status poll rebuilds these arrays from scratch. xyflow re-measures every node it is
	 * handed a new object for, and Svelte destroys and re-creates every edge, so handing
	 * back fresh identities re-renders a graph that did not change. Reuse the previous
	 * object wherever it still deep-equals the new one.
	 */
	function reuseUnchanged<T extends { id: string }>(previous: T[], next: T[]): T[] {
		const previousById = new Map(previous.map((item) => [item.id, item]))
		let changed = previous.length !== next.length
		const reconciled = next.map((item, index) => {
			const before = previousById.get(item.id)
			if (before && deepEqual(before, item)) {
				changed ||= previous[index] !== before
				return before
			}
			changed = true
			return item
		})
		return changed ? reconciled : previous
	}

	// Keyed by the source node, so a node that survived reconciliation keeps its offset
	// object too — remapping every node would undo the identity reuse above.
	let offsetNodeCache = new WeakMap<Node, Node>()
	let offsetCacheKey: string | undefined = undefined

	// Only reframe two or three regular columns. Nested or annotated layouts can have
	// other horizontal offsets, which must stay aligned with the layout engine.
	const branchLayout = $derived.by(() => {
		if (!compactNodes || !width) return
		const step = NODE.width + NODE.gap.horizontal
		let columns = 0
		let hasBranch = false
		for (const node of nodes) {
			const center = Math.abs(node.position.x + NODE.width / 2)
			if (node.type === 'note' || (node.type && AI_TOOL_NODE_TYPES.includes(node.type))) return
			if (center === 0 || center === LOOP_INDENT) continue
			const nodeColumns = center === step / 2 ? 2 : center === step ? 3 : 0
			if (!nodeColumns || (columns && columns !== nodeColumns)) return
			columns = nodeColumns
			if (node.type === 'branchOneStart' || node.type === 'branchAllStart') hasBranch = true
			else if (node.type !== 'module') return
		}
		if (!hasBranch || width >= (columns === 2 ? 560 : columns * step - NODE.gap.horizontal)) return
		const columnWidth = Math.floor(width / columns) - 16
		return { columns, width: Math.max(152, Math.min(NODE.width, columnWidth)) }
	})

	// Derived nodes with yOffset applied to all nodes uniformly and selectable flag set to false if notSelectable is true
	const nodesWithOffset = $derived.by(() => {
		const cacheKey = `${yOffset}:${notSelectable}:${branchLayout?.columns}:${branchLayout?.width}`
		if (cacheKey !== offsetCacheKey) {
			offsetNodeCache = new WeakMap<Node, Node>()
			offsetCacheKey = cacheKey
		}
		return nodes.map((node) => {
			const cached = offsetNodeCache.get(node)
			if (cached) {
				return cached
			}
			const mapped =
				node.type && !AI_TOOL_NODE_TYPES.includes(node.type)
					? {
							...node,
							position: { ...node.position, y: node.position.y + yOffset },
							selectable: notSelectable ? false : node.selectable
						}
					: {
							...node,
							selectable: notSelectable ? false : node.selectable
						}
			if (branchLayout) {
				const w = branchLayout.width
				const center = node.position.x + NODE.width / 2
				if (Math.abs(center) > LOOP_INDENT) {
					mapped.width = w
					const column = center / (NODE.width + NODE.gap.horizontal)
					mapped.position.x = column * (w + 16) - w / 2
				} else if (branchLayout.columns === 3 && node.type === 'module') {
					mapped.width = w
					mapped.position.x = center - w / 2
				}
			}
			offsetNodeCache.set(node, mapped)
			return mapped
		})
	})

	// Note feature state

	function isSimplifiable(modules: FlowModule[] | undefined): boolean {
		if (!modules || modules?.length !== 2) {
			return false
		}
		if (isTriggerStep(modules?.[0])) {
			let secondValue = modules?.[1].value
			return secondValue.type == 'forloopflow'
		}

		return false
	}

	function clearFlowSelection() {
		// Resetting the cache and reassigning `nodes` hands xyflow objects it has not seen, the
		// only lever on its selection available from our own array.
		offsetNodeCache = new WeakMap<Node, Node>()
		nodes = nodes.map((node) => {
			if (node.selected) {
				return { ...node, selected: false }
			}
			return node
		})
	}

	// Keyboard event handling
	function handleKeyDown(event: KeyboardEvent) {
		// This document listener can run before the overlay dismisses itself. The same
		// Escape must not also clear the step underneath it.
		if (
			(event.key === 'Escape' && overlays.val.length > 0) ||
			(event.target instanceof Element && event.target.closest(FLOW_POPUP_SELECTOR))
		) {
			return
		}
		if (
			event.key === 'Escape' &&
			!event.defaultPrevented &&
			!noteMode &&
			(event.target === document.body ||
				(event.target instanceof Element && flowContainer?.contains(event.target))) &&
			sectionZoom?.back()
		) {
			event.preventDefault()
			return
		}
		const node =
			event.target instanceof HTMLElement &&
			flowContainer?.contains(event.target) &&
			event.target.matches('.svelte-flow__node')
				? event.target
				: undefined
		if (
			inspectingRun &&
			node?.matches('.svelte-flow__node-module') &&
			node.dataset.id &&
			(event.key === 'Enter' || event.key === ' ') &&
			!event.repeat &&
			!event.altKey &&
			!event.metaKey &&
			!event.ctrlKey &&
			!event.shiftKey
		) {
			// XYFlow updates its selection on keyboard activation without firing the step click.
			event.preventDefault()
			eventHandler.select(node.dataset.id, undefined)
			return
		}
		if (node && (event.key === 'ContextMenu' || (event.shiftKey && event.key === 'F10'))) {
			const menu = node.querySelector<HTMLButtonElement>('[data-step-actions] button')
			if (menu) {
				event.preventDefault()
				menu.focus()
				menu.click()
				return
			}
		}
		selectionManager.handleKeyDown(event)
		noteManager.handleKeyDown(event)
		if (event.key === 'Escape') {
			if (noteMode) {
				exitNoteMode?.()
			}
		}
		if (
			(event.key === 'Backspace' || event.key === 'Delete') &&
			editMode &&
			!testSession?.viewing
		) {
			const active = document.activeElement
			if (active && active !== document.body && !flowContainer?.contains(active)) {
				return
			}
			if (
				active instanceof HTMLInputElement ||
				active instanceof HTMLTextAreaElement ||
				active?.getAttribute('contenteditable') === 'true'
			) {
				return
			}
			if (noteManager.selectedNoteId && noteEditorContext) {
				noteEditorContext.noteEditor.deleteNote(noteManager.selectedNoteId)
				noteManager.clearNoteSelection()
				return
			}
			if (resolvedModuleIds.length > 1) {
				onDeleteMultiple?.(resolvedModuleIds)
			} else if (resolvedModuleIds.length === 1) {
				onDelete?.(resolvedModuleIds[0])
			} else if (selectedId) {
				onDelete?.(selectedId)
			}
		}
	}

	async function updateStores() {
		if (graph.error) {
			return
		}

		const graphNodeDeps = Object.values(graph.nodes).map((n) => ({
			id: n.id,
			parentIds: n.parentIds,
			subflowHead: n.type === 'subflowBound' && n.data.subflowId === n.id,
			data: { assets: (n.data as any).assets, module: (n.data as any).module }
		}))
		currentGraphNodeDeps = graphNodeDeps

		// Pre-compute extra space per node for assets, AI tools, group notes, group headers
		const resolvedLinkedTools = linkedAgentToolsForScope(
			linkedToolsScope(workspace, linkedToolsPath ?? path)
		)
		const nodeExtraSpace = computeNodeExtraSpace(graphNodeDeps, {
			showAssets: $showAssets ?? true,
			showNotes,
			notes,
			noteTextHeights,
			groupDisplayState,
			insertable,
			flowModuleStates,
			linkedAgentTools: resolvedLinkedTools
		})

		// Layout with extra space baked into sugiyama
		let layoutedNodes = layoutNodes(graphNodeDeps, nodeExtraSpace)
		let newNodes: (Node & NodeLayout)[] = layoutedNodes.map((n) => {
			const merged: Node & NodeLayout = { ...n, ...graph.nodes[n.id] }
			if (compactNodes && merged.type === 'module') {
				merged.domAttributes = {
					'aria-labelledby': stepLabelId(n.id),
					'aria-keyshortcuts': merged.data.editMode ? 'Shift+F10 ContextMenu' : undefined
				}
			}
			const dims = lastGroupDimensions?.get(n.id)
			if (dims) {
				merged.data = { ...merged.data, wrapperWidth: dims.width, wrapperHeight: dims.height }
			}
			return merged
		})

		// Compute AI tool visual nodes (no position remapping)
		let aiToolNodesResult = computeAIToolNodes(
			newNodes,
			eventHandler,
			insertable,
			flowModuleStates,
			resolvedLinkedTools
		)

		let finalNodes: (Node & NodeLayout)[] = [...newNodes, ...aiToolNodesResult.toolNodes]

		// Module IDs hidden inside collapsed groups: a note whose members are all in here has
		// nothing on screen to wrap, so it is skipped.
		const collapsedModuleIds = new Set<string>()
		for (const n of finalNodes) {
			if (n.type === 'collapsedGroup') {
				const modules = (n.data as any)?.modules as FlowModule[] | undefined
				if (modules) {
					for (const m of modules) {
						collapsedModuleIds.add(m.id)
					}
				}
			}
		}

		// Compute note nodes (no position remapping)
		let noteNodesResult = showNotes
			? computeNoteNodes(
					finalNodes.map((n) => ({
						id: n.id,
						position: n.position,
						parentIds: n.parentIds,
						// Only shown assets take room above a node.
						data: { assets: ($showAssets ?? true) ? (n.data as any)?.assets : undefined },
						type: n.type
					})),
					notes ?? [],
					noteTextHeights,
					(noteId: string, height: number) => {
						noteTextHeights[noteId] = height
						noteManager.render()
					},
					editMode,
					noteEditorContext,
					collapsedModuleIds.size > 0 ? collapsedModuleIds : undefined
				)
			: undefined

		// update nodes
		nodes = reuseUnchanged(nodes, [...finalNodes, ...(noteNodesResult?.noteNodes ?? [])])

		edges = reuseUnchanged(edges, [...aiToolNodesResult.toolEdges, ...graph.edges])

		await tick()
		updateHeight()
	}

	function updateHeight() {
		if (nodes.length === 0) {
			height = minHeight
		} else {
			const minY = Math.min(...nodes.map((n) => n.position.y))
			const maxBottom = Math.max(...nodes.map((n) => n.position.y + NODE.height + 100))
			const computed = maxBottom - minY
			height = Math.max(Math.min(computed, maxHeight ?? computed), minHeight)
		}
		onHeight?.(height)
	}

	$effect(() => {
		// Track both bounds — updateHeight() reads both, so missing one (as
		// maxHeight was) leaves height stale when only that bound changes.
		minHeight
		maxHeight
		untrack(() => updateHeight())
	})

	const nodeTypes = {
		input2: InputNode,
		module: ModuleNode,
		failureModule: FailureModuleNode,
		branchAllStart: BranchAllStart,
		branchAllEnd: BranchAllEndNode,
		forLoopEnd: ForLoopEndNode,
		forLoopStart: ForLoopStartNode,
		result: ResultNode,
		whileLoopStart: ForLoopStartNode,
		whileLoopEnd: ForLoopEndNode,
		branchOneStart: BranchOneStart,
		branchOneEnd: BranchOneEndNode,
		subflowBound: SubflowBound,
		noBranch: NoBranchNode,
		trigger: TriggersNode,
		aiTool: AiToolNode,
		newAiTool: NewAiToolNode,
		note: NoteNode,
		collapsedGroup: CollapsedGroupNode,
		groupHead: GroupHeadNode,
		groupEnd: GroupEndNode
	} as any

	const edgeTypes = {
		edge: BaseEdge,
		empty: EmptyEdge,
		dataflowedge: DataflowEdge,
		hiddenedge: HiddenBaseEdge
	} as any

	const proOptions = { hideAttribution: true }

	// onMount(() => {
	// 	centerViewport(width)
	// })
	let yamlEditorDrawer: Drawer | undefined = $state(undefined)
	let diffDrawer: DiffDrawer | undefined = $state(undefined)

	const flowGraphAssetsCtx = getContext<FlowGraphAssetContext | undefined>('FlowGraphAssetContext')

	$effect(() => {
		allowSimplifiedPoll && modules && untrack(() => onModulesChange(modules ?? []))
	})
	$effect(() => {
		readFieldsRecursively(effectiveModules)
		untrack(() => moduleTracker.track($state.snapshot(effectiveModules)))
	})

	// Wire up the diff drawer to the diffManager
	$effect(() => {
		diffManager.setDiffDrawer(diffDrawer)
	})

	let graph = $derived.by(() => {
		moduleTracker.counter
		effectiveModuleActions
		currentGroups
		// The poll replaces `flowJob` on every tick and is what makes the untracked
		// `flowModuleStates` above get re-read, so it stays a dependency. It is deliberately
		// not handed to graphBuilder: anything put there lands in every node and edge's data,
		// and a per-tick value there re-creates the whole graph. Renderers read it from
		// FlowRunStatus instead.
		flowJob
		suspendStatus
		// Dataflow edges hang off the selected step. Selection is otherwise xyflow's own state,
		// so it only rebuilds the graph while those edges are shown.
		if ($useDataflow) selectedId

		const collapsedGroupIds = new Set(
			allGroups
				.filter((g) => groupDisplayState.isRuntimeCollapsed(groupKey(g)))
				.map((g) => groupKey(g))
		)

		if (groupError) {
			return { nodes: {}, edges: [], error: groupError }
		}

		// Use provided structure tree (from proxy) or build locally (diff mode / read-only)
		let gm: FlowStructureNode[] | undefined = groupedModulesProp
		if (!gm) {
			const allGroups = groups ?? []
			const graphGroups = allGroups.map((g) => ({
				...g,
				id: groupKey(g),
				moduleIds: untrack(() =>
					computeGroupModuleIds(g.start_id, g.end_id, getAllModules(effectiveModules ?? []))
				)
			}))
			try {
				gm = buildStructureTree(
					stateSnapshot(untrack(() => effectiveModules) ?? []) as FlowModule[],
					graphGroups
				)
			} catch (e) {
				return { nodes: {}, edges: [], error: e }
			}
		}

		const result = graphBuilder(
			gm,
			untrack(() => effectiveModules),
			{
				disableAi,
				insertable,
				flowModuleStates: untrack(() => flowModuleStates),
				testModuleStates: untrack(() => testModuleStates),
				moduleActions: untrack(() => effectiveModuleActions),
				selectedId: untrack(() => selectedId),
				path,
				newFlow,
				showTriggers: triggerNode,
				inputNames,
				cache,
				earlyStop,
				editMode,
				inspectingRun,
				isOwner,
				isRunning,
				individualStepTests,
				showJobStatus,
				flowHasChanged,
				chatInputEnabled,
				additionalAssetsMap: flowGraphAssetsCtx?.val.additionalAssetsMap
			},
			untrack(() => effectiveFailureModule),
			effectivePreprocessorModule,
			eventHandler,
			success,
			$useDataflow,
			untrack(() => selectedId),
			simplifiableFlow,
			expandedSubflows,
			showNotes,
			collapsedGroupIds
		)
		return { ...result, structureTree: gm }
	})
	const graphHasAssets = $derived(
		nodes.some((n) => ((n.data as { assets?: unknown[] } | undefined)?.assets?.length ?? 0) > 0)
	)
	let hideAssetsToggle = $derived($showAssets && !graphHasAssets)
	let hideNotesToggle = $derived(
		(!notes || notes.length === 0) && !(groups ?? []).some((g) => g.note != null)
	)

	let currentGroupDepths = $derived(
		'structureTree' in graph && graph.structureTree ? computeGroupDepths(graph.structureTree) : {}
	)

	// All groups including those from expanded subflows (for overlay rendering)
	let allGroups = $derived.by(() => {
		const base = groups ?? []
		const subflowGroups = Object.entries(expandedSubflows).flatMap(([id, sf]) =>
			(sf.groups ?? []).map((g) => expandedSubflowGroup(id, g))
		)
		return subflowGroups.length > 0 ? [...base, ...subflowGroups] : base
	})

	// Track groups for re-layout when groups change
	let currentGroups = $derived(groups ?? [])

	/**
	 * An agent's tool calls become nodes, and they land one at a time while the step runs.
	 * Nothing else the graph reads changes as they arrive — the run only appends to an
	 * existing step's state — so without this the tools all appear at once when the step ends.
	 */
	let agentActionsVersion = $derived.by(() => {
		// The editor draws the agent's declared tools and ignores the run's calls, so neither the
		// layout nor the tool nodes can change as they land.
		if (insertable) return ''
		let version = ''
		for (const [id, state] of Object.entries(flowModuleStates ?? {})) {
			const actions = state?.agent_actions
			if (!actions) continue
			version += `${id}:${actions.length}:`
			for (const action of actions) {
				version += `${action.type}/${(action as { function_name?: string }).function_name ?? ''},`
			}
		}
		return version
	})

	$effect(() => {
		;[
			graph,
			allowSimplifiedPoll,
			$showAssets,
			showNotes,
			noteManager.renderCount,
			currentGroups,
			groupDisplayState.renderCount,
			agentActionsVersion,
			// A linked step's tools resolve asynchronously; recompute tool nodes when they land.
			linkedAgentToolsVersion()
		]
		untrack(async () => {
			await updateStores()
		})
	})

	// Add global keyboard event listener for selection controls
	const hostActive = overlayHostActive()
	onMount(() => {
		function globalKeyDownHandler(event: KeyboardEvent) {
			if (!hostActive()) return
			handleKeyDown(event)
		}

		document.addEventListener('keydown', globalKeyDownHandler)

		return () => {
			document.removeEventListener('keydown', globalKeyDownHandler)
		}
	})

	// DOM event handling for pane clicks in rect-select mode
	$effect(() => {
		// Only add manual handling when in rect-select mode
		if (selectionManager.mode !== 'rect-select') {
			return
		}

		function paneClickHandler(event: Event) {
			// Find the pane within our specific flow container
			const pane = flowContainer?.querySelector('.svelte-flow__pane')
			if (!pane || !event.target || !pane.contains(event.target as Element)) {
				return
			}

			// Don't trigger if clicking on nodes or UI elements
			const target = event.target as Element
			if (
				target.closest('.svelte-flow__node') ||
				target.closest('button') ||
				target.closest('[role="button"]') ||
				target.closest('.svelte-flow__controls')
			) {
				return
			}

			// Trigger the same logic as onpaneclick
			document.dispatchEvent(new Event('focus'))
			selectionManager.clearSelection()
		}

		const pane = flowContainer?.querySelector('.svelte-flow__pane')
		if (pane) {
			pane.addEventListener('click', paneClickHandler)
		}

		return () => {
			const pane = flowContainer?.querySelector('.svelte-flow__pane')
			if (pane) {
				pane.removeEventListener('click', paneClickHandler)
			}
		}
	})

	let showDataflow = $derived(
		selectedId !== undefined &&
			selectedId !== null &&
			selectedId !== FLOW_OVERVIEW_ID &&
			!selectedId?.startsWith('constants') &&
			!selectedId?.startsWith('settings') &&
			selectedId !== 'failure' &&
			selectedId !== 'preprocessor' &&
			selectedId !== 'Result' &&
			selectedId !== 'Trigger'
	)
	const graphItems = $derived<Item[]>(
		editMode && testSession
			? [
					{
						displayName: 'Step IDs',
						toggle: showStepIds,
						action: () => {
							showStepIds = !showStepIds
						}
					},
					{
						displayName: 'Add step buttons',
						toggle: showInsertButtons,
						action: () => {
							showInsertButtons = !showInsertButtons
						}
					},
					{
						displayName: 'Data connections',
						tooltip: 'Show connections to the selected step',
						toggle: !!$useDataflow,
						action: () => {
							$useDataflow = !$useDataflow
						}
					},
					{
						displayName: 'Assets',
						hide: hideAssetsToggle,
						toggle: !!$showAssets,
						action: () => {
							$showAssets = !$showAssets
						}
					},
					{
						displayName: 'Notes',
						hide: hideNotesToggle,
						toggle: showNotes,
						action: () => {
							showNotes = !showNotes
						}
					}
				]
			: []
	)
	let debouncedWidth: number | undefined = $state(undefined)
	let timeout: number | undefined = $state(undefined)
	$effect(() => {
		if (!debouncedWidth) {
			return
		}
		if (untrack(() => width) == undefined) {
			width = debouncedWidth
			return
		}
		if (untrack(() => timeout)) {
			clearTimeout(untrack(() => timeout))
		}
		timeout = setTimeout(() => {
			if (debouncedWidth && untrack(() => width) != debouncedWidth) {
				width = debouncedWidth
			}
		}, 10)
	})

	let viewportResizer: ViewportResizer | undefined = $state(undefined)
	let viewportSynchronizer: ViewportSynchronizer | undefined = $state(undefined)

	export function isNodeVisible(nodeId: string): boolean {
		return viewportResizer?.isNodeVisible(nodeId) ?? false
	}

	export function zoomIn() {
		viewportSynchronizer?.zoomIn()
	}

	export function zoomOut() {
		viewportSynchronizer?.zoomOut()
	}

	export function enableNotes() {
		if (!showNotes) {
			showNotes = true
		}
	}

	let latestReload = 0

	/** Flow an expanded subflow node stands for, read from the step it inlines: the edited
	 * flow for a top-level expansion, the enclosing expansion's modules otherwise. */
	function expandedSubflowPath(nodeId: string): string | undefined {
		const parentId = expandedSubflowParentId(nodeId)
		const parentModules = parentId == undefined ? modules : expandedSubflows[parentId]?.modules
		const stepId = parseExpandedSubflowId(nodeId)?.leaf ?? nodeId
		const value = parentModules && findStepPath(parentModules, stepId)?.target.value
		return value && value.type === 'flow' ? value.path : undefined
	}

	/** Refetch the steps inlined by every expanded subflow, e.g. after one was deployed from
	 * the flow editor drawer. Outermost first, so a nested expansion resolves its path from
	 * its refreshed parent: a step now pointing at another flow must not keep rendering the
	 * one it pointed at when it was expanded. */
	export async function reloadExpandedSubflows() {
		const reload = ++latestReload
		const ids = Object.keys(expandedSubflows).sort(
			(a, b) =>
				(parseExpandedSubflowId(a)?.subflowSteps.length ?? 0) -
				(parseExpandedSubflowId(b)?.subflowSteps.length ?? 0)
		)
		for (const id of ids) {
			// A later reload owns the state from here on.
			if (reload !== latestReload) return
			const expansion = expandedSubflows[id]
			if (expansion == undefined) continue
			const path = expandedSubflowPath(id)
			if (path == undefined) {
				delete expandedSubflows[id]
				continue
			}
			try {
				const flow = await FlowService.getFlowByPath({ workspace: workspace, path })
				if (reload !== latestReload) return
				// While this request was in flight the user may have collapsed the expansion, or
				// collapsed it and re-expanded onto another flow: only commit onto the very
				// expansion this response was fetched for.
				if (expandedSubflows[id] !== expansion) continue
				expandedSubflows[id] = expandedSubflowOf(flow)
			} catch (err) {
				sendUserToast(`Could not reload expanded subflow ${path}: ${err.body ?? err}`, true)
			}
		}
		expandedSubflows = expandedSubflows
	}

	export function createGroupFromSelection(ids: string[]) {
		if (groupEditorCtx?.groupEditor) {
			groupEditorCtx.groupEditor.createGroup(ids, currentGraphNodeDeps)
			tick().then(() => {
				clearFlowSelection()
				selectionManager.clearSelection()
			})
		}
	}

	let visibleSelectedIds = $derived(
		selectionManager.selectedIds.filter((id) => nodesWithOffset.some((n) => n.id === id))
	)
	let isMovingSelection = $derived(movingIds != null && movingIds.length > 0)

	// One list for the selection's "..." dropdown and the pane's right-click menu.
	let selectionMenuItems: Item[] = $derived(
		!multiSelectEnabled || visibleSelectedIds.length < 2
			? []
			: isMovingSelection
				? [
						{
							displayName: 'Cancel move',
							icon: X,
							type: 'delete',
							action: () => onMoveMultiple?.(movingIds ?? [])
						}
					]
				: resolvedModuleIds.length === 0
					? []
					: [
							{
								displayName: 'Move',
								icon: Move,
								action: () => onMoveMultiple?.(resolvedModuleIds),
								disabled: !canMoveSelected
							},
							{
								displayName: 'Duplicate',
								icon: Copy,
								action: () => onDuplicateMultiple?.(resolvedModuleIds)
							},
							{
								displayName: `Delete (${resolvedModuleIds.length})`,
								icon: Trash2,
								type: 'delete',
								shortcut: isMac() ? '⌫' : 'Del',
								action: () => onDeleteMultiple?.(resolvedModuleIds)
							},
							...(groupEditorCtx?.groupEditor
								? [
										{
											displayName: 'Create group',
											icon: Group,
											action: () => createGroupFromSelection(visibleSelectedIds),
											disabled: !groupEditorCtx.canCreateGroup.val
										}
									]
								: [])
						]
	)

	// Keep the full diagram for canvas-only content, so notes, links and changes never disappear.
	let preferDiagram = $state(false)
	const outline = $derived.by(() => {
		if (
			!compactNodes ||
			notSelectable ||
			noteMode ||
			notes?.length ||
			groups?.length ||
			chatInputEnabled ||
			diffManager.mergedFlow ||
			effectivePreprocessorModule ||
			effectiveFailureModule ||
			Object.keys(expandedSubflows).length ||
			$useDataflow ||
			($showAssets !== false && graphHasAssets) ||
			nodes.some((n) => n.type && AI_TOOL_NODE_TYPES.includes(n.type))
		)
			return
		const structure = outlineStructure(effectiveModules ?? [], inspectingRun)
		return structure.supported ? structure : undefined
	})
	const offerOutline = $derived(
		!!outline &&
			(outline.deep ||
				(width > 0 &&
					width < 560 &&
					(inspectingRun
						? outline.width >= 2 || (effectiveModules?.length ?? 0) > 4
						: outline.width >= 3)))
	)
	let sectionZoom = $state<GraphSectionZoom>()
	const showOutline = $derived(offerOutline && !preferDiagram)
	const canPreviewResults = $derived(
		traceRun &&
			((flowRunStatus.flowJob?.type === 'CompletedJob' &&
				flowRunStatus.flowJob.success &&
				!flowRunStatus.flowJob.is_skipped) ||
				Object.values(flowModuleStates ?? {}).some(
					(state) => state.type === 'Success' && !state.skipped
				))
	)
	async function togglePreviews() {
		const pane = showOutline
			? flowContainer?.querySelector<HTMLElement>('[data-flow-scroll]')
			: flowContainer
		const atEnd =
			pane && pane.scrollTop > 0 && pane.scrollHeight - pane.scrollTop - pane.clientHeight < 2
		previewFor = previewValues ? undefined : previewKey
		await tick()
		if (atEnd && pane.isConnected) pane.scrollTop = pane.scrollHeight
	}

	const modifierKey = isMac() ? 'Meta' : 'Control'
</script>

{#snippet resultToggle()}
	<Button
		unifiedSize="sm"
		variant={showOutline ? 'default' : 'subtle'}
		startIcon={{ icon: previewValues ? EyeOff : Eye }}
		iconOnly={!showOutline && width < (offerOutline ? 425 : 320)}
		aria-label={previewValues ? 'Hide values' : 'Show values'}
		title={previewValues
			? 'Hide result previews'
			: 'Show step results on the graph. They can contain private information.'}
		onClick={togglePreviews}
	>
		{previewValues ? 'Hide values' : 'Show values'}
	</Button>
{/snippet}

{#if insertable}
	<!-- Dynamic: the YAML editor is monaco, which read-only graphs (run previews) never need. -->
	{#await import('../flows/header/FlowYamlEditor.svelte') then FlowYamlEditor}
		<FlowYamlEditor.default bind:drawer={yamlEditorDrawer} />
	{/await}
{/if}
{#if canUseDiffDrawer}
	<DiffDrawer bind:this={diffDrawer} />
{/if}
<div
	data-flow-scroll
	style={`height: ${height}px; max-height: ${maxHeight}px;`}
	class="relative {showOutline
		? 'overflow-clip bg-surface-secondary'
		: 'overflow-y-auto overflow-x-clip'} {outerDivClass}"
	bind:clientWidth={debouncedWidth}
	bind:this={flowContainer}
>
	{#if graph?.error}
		<div class="center-center p-2 mt-20">
			<Alert title="Error parsing the flow" type="error" class="max-w-1/2">
				{graph.error}

				<Button
					color="red"
					size="xs"
					btnClasses="mt-2 w-min"
					on:click={() => yamlEditorDrawer?.openDrawer()}>Open YAML editor</Button
				>
			</Alert>
		</div>
	{:else}
		<SvelteFlowProvider>
			<ViewportResizer
				{height}
				{width}
				nodes={nodesWithOffset}
				frameTop={(editMode && testSession) || compact ? topPadding : undefined}
				bind:this={viewportResizer}
			/>
			{#if moveManager}
				<DragCoordinator
					{moveManager}
					eventHandlers={eventHandler}
					{edges}
					nodes={nodesWithOffset}
				/>
			{/if}
			{#if sharedViewport && onViewportChange}
				<ViewportSynchronizer
					{sharedViewport}
					onLocalChange={onViewportChange}
					bind:this={viewportSynchronizer}
				/>
			{/if}
			<PaneContextMenu {editMode} {selectionMenuItems} bind:this={paneContextMenu} />
			<SvelteFlow
				aria-label="Flow graph"
				class={showOutline ? 'invisible pointer-events-none [&_*]:!invisible' : ''}
				inert={showOutline}
				aria-hidden={showOutline}
				ariaLabelConfig={{
					'node.a11yDescription.default': nodeHelp,
					'node.a11yDescription.keyboardDisabled': nodeHelp
				}}
				edgesFocusable={false}
				onpaneclick={() => {
					document.dispatchEvent(new Event('focus'))
					selectionManager.clearSelection()
				}}
				onpanecontextmenu={({ event }) => {
					paneContextMenu?.onPaneContextMenu(event)
				}}
				onnodedragstop={(event) => {
					const node = event.targetNode
					if (node && node.type === 'note') {
						const positionWithOffset = {
							x: node.position.x,
							y: node.position.y - yOffset
						}
						onNotePositionUpdate?.(node.id, positionWithOffset)
					}
				}}
				onmove={(event, viewport) => {
					viewportSynchronizer?.handleLocalViewportChange(event, viewport)
				}}
				nodes={nodesWithOffset}
				{edges}
				{edgeTypes}
				{nodeTypes}
				{height}
				{width}
				minZoom={0.2}
				maxZoom={1.6}
				connectionLineType={ConnectionLineType.SmoothStep}
				defaultEdgeOptions={{ type: 'smoothstep' }}
				preventScrolling={scroll}
				selectionOnDrag={selectionManager.mode === 'rect-select'}
				elementsSelectable={true}
				selectionMode={SelectionMode.Partial}
				selectionKey={selectionManager.mode === 'rect-select' || !editMode ? null : modifierKey}
				panActivationKey={selectionManager.mode === 'rect-select' ? modifierKey : null}
				panOnDrag={selectionManager.mode === 'rect-select' ? [1] : true}
				zoomOnDoubleClick={false}
				elevateNodesOnSelect={false}
				{proOptions}
				multiSelectionKey={'Shift'}
				deleteKey={null}
				nodesDraggable={false}
				onnodepointerenter={({ node }) => (hoveredNodeId = node.id)}
				onnodepointerleave={() => (hoveredNodeId = undefined)}
				--background-color={false}
			>
				<div
					class={['absolute inset-0 !bg-surface-secondary h-full', readOnlyCanvas && 'hatched']}
					id="flow-graph-v2"
				></div>

				{#if noteMode}
					<NoteTool {exitNoteMode} {yOffset} />
				{/if}

				{#if multiSelectEnabled}
					<SelectionBoundingBox
						selectedNodes={visibleSelectedIds}
						allNodes={nodesWithOffset as (Node & { type: string })[]}
						menuItems={selectionMenuItems}
						onMoveSelected={() => onMoveMultiple?.(resolvedModuleIds)}
						onCancelMove={() => onMoveMultiple?.(movingIds ?? [])}
						{canMoveSelected}
						isMoving={isMovingSelection}
						{resolvedModuleIds}
					/>
				{/if}

				<GroupOverlay
					allNodes={nodesWithOffset as (Node & { type: string })[]}
					groups={allGroups}
					groupDepths={currentGroupDepths}
				/>

				<SubflowOverlay
					allNodes={nodesWithOffset as (Node & { type: string })[]}
					{hoveredNodeId}
					selectedIds={selectionManager.selectedIds}
				/>

				<!-- SelectionTool for handling selection changes and filtering -->
				<SelectionTool {selectionManager} />

				{#if leftHeader}
					<div class="absolute top-2 left-2 z-10">
						{@render leftHeader()}
					</div>
				{:else}
					<!-- Their built-in glyphs are fill-based and sized differently from every other
					     icon in the editor, so the bar is built from lucide throughout. -->
					<Controls
						class="wm-flow-controls"
						role="group"
						aria-label="Graph controls"
						position={controlsPosition === 'bottom' ? 'bottom-right' : 'top-right'}
						orientation="horizontal"
						showZoom={false}
						showFitView={false}
						showLock={false}
					>
						{#if canPreviewResults && !showOutline}
							<div class="flex items-center border-r bg-surface">{@render resultToggle()}</div>
						{/if}
						<GraphZoomControls
							fitViewNodes={(branchLayout ? nodesWithOffset : nodes).filter(
								(n) => n.type !== 'note'
							)}
							{fitOnLoad}
							canvasWidth={width}
							canvasHeight={height}
						/>
						{#if multiSelectEnabled}
							<div class="flex items-center gap-2">
								<Tooltip>
									<ControlButton
										aria-label={selectionManager.mode === 'rect-select'
											? 'Switch to pan'
											: 'Switch to box selection'}
										onclick={() => {
											selectionManager.mode =
												selectionManager.mode === 'normal' ? 'rect-select' : 'normal'
										}}
									>
										{#if selectionManager.mode === 'rect-select'}
											<MousePointer size="14" />
										{:else}
											<Hand size="14" />
										{/if}
									</ControlButton>
									{#snippet text()}
										<div class="flex flex-col gap-2">
											<div class="flex items-center gap-2">
												<Hand size="14" />
												<span class="text-secondary"
													><strong class="text-primary">Grab</strong>: Click and drag to pan. Hold
													<kbd class="text-primary text-lg">{getModifierKey()}</kbd> to box select.</span
												>
											</div>
											<div class="flex items-center gap-2">
												<MousePointer size="14" />
												<span class="text-secondary"
													><strong class="text-primary">Select</strong> Click and drag to box
													select. Hold
													<kbd class="text-primary text-lg">{getModifierKey()}</kbd> to pan.</span
												>
											</div>
										</div>
									{/snippet}
								</Tooltip>
							</div>
						{/if}
						{#if download}
							<ControlButton
								onclick={() => {
									try {
										localStorage.setItem(
											'svelvet',
											encodeState({ modules, failureModule, preprocessorModule, notes, groups })
										)
									} catch (e) {
										console.error('error interacting with local storage', e)
									}
									window.open('/view_graph', '_blank')
								}}
								class="!bg-surface"
								title="Open the graph in a new tab"
								aria-label="Open the graph in a new tab"
							>
								<Expand size="14" />
							</ControlButton>
						{/if}
						<FlowPanelPlacementPicker variant="control" placement="top-end" {graphItems} />
					</Controls>

					{#if !graphItems.length}
						<Controls
							position="top-left"
							role="group"
							aria-label="Graph display options"
							orientation="vertical"
							showLock={false}
							showZoom={false}
							showFitView={false}
							class="!shadow-none gap-3"
							style={leftHeader ? 'margin-top: 40px;' : ''}
						>
							{#if !hideAssetsToggle}
								<Toggle bind:checked={$showAssets} size="xs" options={{ right: 'Assets' }} />
							{/if}
							{#if !hideNotesToggle}
								<Toggle bind:checked={showNotes} size="xs" options={{ right: 'Notes' }} />
							{/if}
							{#if showDataflow}
								<Toggle bind:checked={$useDataflow} size="xs" options={{ right: 'Dataflow' }} />
							{/if}
						</Controls>
					{/if}
				{/if}
			</SvelteFlow>
			{#if compactNodes && !showOutline && !notSelectable && !diffManager.mergedFlow && !$useDataflow}
				<GraphSectionZoom
					bind:this={sectionZoom}
					nodes={nodesWithOffset}
					columnWidth={branchLayout?.width}
					hidden={!!noteMode || isMovingSelection || selectionManager.mode === 'rect-select'}
				/>
			{/if}
		</SvelteFlowProvider>
		{#if offerOutline && outline}
			{#if showOutline}
				<FlowOutline
					modules={effectiveModules ?? []}
					structure={outline}
					session={editMode ? testSession : undefined}
					runJob={inspectedJob}
					states={flowModuleStates}
					{onSelect}
					{onSelectedIteration}
					{triggerNode}
					showJobStatus={showJobStatus || inspectingRun}
					{width}
					eventHandlers={eventHandler}
					{newFlow}
					{disableAi}
				/>
				{#if canPreviewResults}
					<div class="absolute bottom-4 left-4 z-10">{@render resultToggle()}</div>
				{/if}
			{/if}
			<div class="absolute bottom-4 z-10 {showOutline ? 'right-4' : 'left-4'}">
				<Button
					variant="default"
					unifiedSize="sm"
					startIcon={{ icon: showOutline ? Workflow : ListTree }}
					onClick={() => (preferDiagram = showOutline)}
				>
					{showOutline
						? outline.deep
							? 'Full diagram'
							: 'Diagram'
						: outline.deep
							? 'Overview'
							: 'Outline'}
				</Button>
			</div>
		{/if}
	{/if}
</div>

<style lang="postcss">
	:global(.svelte-flow__edge-path.wm-run-path) {
		@apply stroke-current text-secondary opacity-80;
		stroke-width: 1.5;
	}

	:global(.svelte-flow__edge-path.wm-running-edge) {
		@apply stroke-orange-400 dark:stroke-orange-300;
		stroke-width: 1.5;
	}

	:global(.svelte-flow__handle) {
		opacity: 0;
	}

	/* xy-flow's own rules are nested, so `.svelte-flow__controls-button svg` and the like
	   match ours exactly and load order decides. Scoping by the class we pass to <Controls>
	   outranks them instead of racing them. */
	:global(.svelte-flow__controls.wm-flow-controls) {
		/* Name the colour rather than leaning on the base layer's bare `.border`: preflight
		   sets a light `border-color` on every element, so whenever that base rule does not
		   make it into the bundle alongside this one the bar draws a white outline. */
		@apply overflow-hidden rounded-md border border-border-light;
		box-shadow: none;
	}
	:global(.wm-flow-controls .svelte-flow__controls-button) {
		@apply bg-surface text-primary;
		width: 32px;
		height: 30px;
		padding: 8px;
	}
	:global(.wm-flow-controls .svelte-flow__controls-button:hover) {
		@apply bg-surface-hover;
	}
	:global(.wm-flow-controls.horizontal .svelte-flow__controls-button) {
		@apply border-r border-gray-200 dark:border-gray-700;
	}
	:global(.wm-flow-controls.horizontal .svelte-flow__controls-button:last-child) {
		@apply border-r-0;
	}
	/* Every glyph in this bar is lucide, so undo their base `fill: currentColor` — it beats
	   lucide's inline fill="none" and would flood the stroke icons solid — and lift the
	   12px cap that keeps them off the editor's icon scale. */
	:global(.wm-flow-controls .svelte-flow__controls-button svg) {
		max-width: 16px;
		max-height: 16px;
		fill: none;
		stroke: currentColor;
	}

	:global(.svelte-flow__edgelabel-renderer) {
		@apply z-50;
	}

	:global(.svelte-flow__selection) {
		display: none;
		pointer-events: none;
	}

	:global(.svelte-flow__selection-wrapper) {
		pointer-events: none !important;
	}
</style>
