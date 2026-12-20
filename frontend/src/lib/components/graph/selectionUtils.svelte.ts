import type { Node } from '@xyflow/svelte'

/** Intent attached to a `selectId` call. `true` opens the panel even for ids that
 * would not normally trigger it; `false` marks an incidental selection (what remains
 * after a delete) and keeps it shut; omitted uses the default rules. */
export type SelectIntentOptions = {
	openPanel?: boolean
}

/** Panels reached from toolbar buttons or dedicated graph nodes rather than step
 * modules. They open on a single selection; step modules deliberately do not. */
const FLOW_LEVEL_PANEL_IDS = new Set([
	'constants',
	'failure',
	'preprocessor',
	'Input',
	'Result',
	'Trigger'
])

/** What an empty selection resolves to: the flow as a whole, which in the flow editor is the
 * run on screen. No step can take it, since a step id holds no dash. */
export const FLOW_OVERVIEW_ID = 'flow-overview'

// A popover can keep focus on its trigger or move it into content portalled inside the editor.
export const FLOW_POPUP_SELECTOR = '[role="menu"], [data-popover][data-state="open"]'

export function isFlowLevelPanelTarget(id: string): boolean {
	// 'settings-' prefixed, not 'settings' prefixed: step ids are user-editable, so a
	// step renamed settings_v2 must not be mistaken for the flow's settings panel.
	return (
		id === 'settings' ||
		id === FLOW_OVERVIEW_ID ||
		id.startsWith('settings-') ||
		FLOW_LEVEL_PANEL_IDS.has(id)
	)
}

export class SelectionManager {
	#selectedNodes = $state<Node[] | { id: string }[]>([])
	#selectionMode = $state<'normal' | 'rect-select'>('normal')
	#clearGraphSelection: () => void = () => {}
	#selectListeners = new Set<(id: string, opts?: SelectIntentOptions) => void>()

	constructor() {}

	setClearGraphSelection(clearGraphSelection: () => void) {
		this.#clearGraphSelection = clearGraphSelection
	}

	/** Reselecting a step can reopen its panel and return the graph to its path. */
	onSelectIntent(listener: (id: string, opts?: SelectIntentOptions) => void) {
		this.#selectListeners.add(listener)
		return () => {
			this.#selectListeners.delete(listener)
		}
	}

	selectId(id: string, opts?: SelectIntentOptions) {
		for (const listener of this.#selectListeners) listener(id, opts)
		if (this.#selectedNodes.length === 1 && this.#selectedNodes[0].id === id) {
			return
		}
		this.#clearGraphSelection()
		this.#selectedNodes = [{ id }]
	}

	getSelectedId(): string {
		if (this.#selectedNodes.length === 0) {
			return FLOW_OVERVIEW_ID
		}
		const selectedNode = this.#selectedNodes[0]

		if (selectedNode['type'] === 'branchOneEnd') {
			const id = selectedNode.id.replace(/-end$/, '')
			if (id !== '') {
				return id
			}
		} else if (selectedNode['type'] === 'branchAllEnd') {
			const id = selectedNode.id.replace(/-end$/, '')
			if (id !== '') {
				return id
			}
		} else if (selectedNode['type'] === 'forLoopStart') {
			const id = selectedNode.id.replace(/-start$/, '')
			if (id !== '') {
				return id
			}
		} else if (selectedNode['type'] === 'forLoopEnd') {
			const id = selectedNode.id.replace(/-end$/, '')
			if (id !== '') {
				return id
			}
		} else if (selectedNode['type'] === 'subflowBound') {
			const id = selectedNode.id.replace(/-subflow-end$/, '')
			if (id !== '') {
				return id
			}
		}
		return selectedNode.id
	}

	get mode() {
		return this.#selectionMode
	}

	set mode(mode: 'normal' | 'rect-select') {
		this.#selectionMode = mode
	}

	get selectedIds() {
		if (this.#selectedNodes.length === 0) {
			return [FLOW_OVERVIEW_ID]
		}
		return [...this.#selectedNodes.map((node) => node.id)]
	}

	// Select nodes with optional hierarchical selection
	selectNodes(nodes: Node[]) {
		// Guard against empty nodeIds or uninitialized state
		if (!nodes || nodes.length === 0) {
			this.clearSelection()
			return
		}

		// Before the same-id early return, like `selectId`: re-selecting an already
		// selected node must still be able to reopen its panel.
		if (nodes.length === 1) {
			for (const listener of this.#selectListeners) listener(nodes[0].id)
		}

		// If the new selection is the same as the current selection, do nothing
		const newIds = nodes.map((n) => n.id).join(',')
		const currentIds = this.#selectedNodes.map((n) => n.id).join(',')
		if (newIds === currentIds) {
			return
		}

		this.#selectedNodes = nodes
	}

	// Select multiple nodes by their IDs
	selectByIds(ids: string[]) {
		if (!ids || ids.length === 0) {
			this.clearSelection()
			return
		}
		this.#selectedNodes = ids.map((id) => ({ id }))
	}

	// Clear all selections
	clearSelection() {
		this.#selectedNodes = [{ id: FLOW_OVERVIEW_ID }]
	}

	// Check if a node is selected
	isNodeSelected(nodeId: string): boolean {
		return this.#selectedNodes.some((node) => node.id === nodeId)
	}

	// Handle keyboard shortcuts
	handleKeyDown(event: KeyboardEvent) {
		if (event.key === 'Escape') {
			// Escape key clears selection regardless of mode
			this.clearSelection()
			this.#clearGraphSelection()
		}
	}
}
