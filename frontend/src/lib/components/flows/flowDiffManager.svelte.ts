/**
 * Flow Diff Manager
 *
 * A reusable store for managing flow diff state and module actions, used by the read-only
 * flow diff views.
 */

import type { ExtendedOpenFlow } from './types'
import type { FlowValue } from '$lib/gen'
import type { ModuleActionInfo } from './flowDiff'
import { buildFlowTimeline } from './flowDiff'
import { findModuleInFlow } from './flowTree'
import type DiffDrawer from '../DiffDrawer.svelte'
import { SPECIAL_MODULE_IDS } from '../copilot/chat/shared'

export type FlowDiffManager = ReturnType<typeof createFlowDiffManager>

/**
 * Creates a flow diff manager instance
 */
export function createFlowDiffManager() {
	// State: snapshot of flow before changes
	let beforeFlow = $state<ExtendedOpenFlow | undefined>(undefined)

	// State: current flow (after changes)
	let currentFlow = $state<FlowValue | undefined>(undefined)

	// State: merged flow containing both original and modified/removed modules
	let mergedFlow = $state<FlowValue | undefined>(undefined)

	// State: current input schema
	let currentInputSchema = $state<Record<string, any> | undefined>(undefined)

	// State: whether to mark removed modules as shadowed (for side-by-side view)
	let markRemovedAsShadowed = $state(false)

	// State: module actions tracking changes (added/modified/removed/shadowed)
	let moduleActions = $state<Record<string, ModuleActionInfo>>({})

	// Reference to DiffDrawer component for showing module diffs (not reactive)
	let diffDrawer: DiffDrawer | undefined = undefined

	// Auto-compute diff when beforeFlow or currentFlow changes
	$effect(() => {
		if (beforeFlow && currentFlow) {
			const timeline = buildFlowTimeline(beforeFlow.value, currentFlow, {
				markRemovedAsShadowed: markRemovedAsShadowed
			})

			// Store the merged flow for rendering
			mergedFlow = timeline.mergedFlow

			// Update module actions
			const newActions = { ...timeline.afterActions }

			// Check for input schema changes
			if (beforeFlow.schema && currentInputSchema) {
				const schemaChanged =
					JSON.stringify(beforeFlow.schema) !== JSON.stringify(currentInputSchema)
				if (schemaChanged) {
					newActions[SPECIAL_MODULE_IDS.INPUT] = { action: 'modified' }
				}
			}

			updateModuleActions(newActions)
		} else if (!beforeFlow) {
			// Clear module actions and merged flow when no snapshot
			mergedFlow = undefined
			updateModuleActions({})
		}
	})

	/**
	 * Helper to update moduleActions and notify listeners
	 */
	function updateModuleActions(newActions: Record<string, ModuleActionInfo>) {
		moduleActions = newActions
	}

	/**
	 * Set the before flow snapshot for diff computation
	 */
	function setBeforeFlow(flow: ExtendedOpenFlow | undefined) {
		beforeFlow = flow
	}

	/**
	 * Set the current flow state for diff computation
	 */
	function setCurrentFlow(flow: FlowValue | undefined) {
		currentFlow = flow
	}

	/**
	 * Set the current input schema for tracking schema changes
	 */
	function setCurrentInputSchema(schema: Record<string, any> | undefined) {
		currentInputSchema = schema
	}

	/**
	 * Set whether to mark removed modules as shadowed (for side-by-side view)
	 */
	function setMarkRemovedAsShadowed(value: boolean) {
		markRemovedAsShadowed = value
	}

	/**
	 * Set module actions directly (useful when actions are computed elsewhere)
	 */
	function setModuleActions(actions: Record<string, ModuleActionInfo>) {
		updateModuleActions(actions)
	}

	/**
	 * Set the DiffDrawer instance for showing module diffs
	 */
	function setDiffDrawer(drawer: DiffDrawer | undefined) {
		diffDrawer = drawer
	}

	/**
	 * Show diff for a specific module or Input schema
	 */
	function showModuleDiff(moduleId: string) {
		if (!diffDrawer || !beforeFlow) return

		if (moduleId === SPECIAL_MODULE_IDS.INPUT) {
			// Show input schema diff
			diffDrawer.openDrawer()
			diffDrawer.setDiff({
				mode: 'simple',
				title: 'Flow Input Schema Diff',
				original: { schema: beforeFlow.schema ?? {} },
				current: { schema: currentInputSchema ?? {} }
			})
		} else {
			// Show module diff
			const beforeModule = findModuleInFlow(beforeFlow.value, moduleId) ?? undefined
			const afterModule = currentFlow
				? (findModuleInFlow(currentFlow, moduleId) ?? undefined)
				: undefined

			if (beforeModule && afterModule) {
				diffDrawer.openDrawer()
				diffDrawer.setDiff({
					mode: 'simple',
					title: `Module Diff: ${moduleId}`,
					original: beforeModule,
					current: afterModule
				})
			}
		}
	}

	return {
		// State accessors
		get beforeFlow() {
			return beforeFlow
		},
		get mergedFlow() {
			return mergedFlow
		},
		get moduleActions() {
			return moduleActions
		},

		// Snapshot management
		setBeforeFlow,
		setCurrentFlow,
		setCurrentInputSchema,
		setMarkRemovedAsShadowed,

		// Module actions management
		setModuleActions,

		// Diff drawer management
		setDiffDrawer,
		showModuleDiff
	}
}
