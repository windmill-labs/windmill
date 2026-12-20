/**
 * Flow Diff Manager
 *
 * A reusable store for managing flow diff state, module actions, and accept/reject operations.
 * This decouples diff management from specific UI components (like AI chat) and makes it
 * available for any use case that needs to track and apply flow changes.
 */

import type { ExtendedOpenFlow } from './types'
import type { FlowModule, FlowValue } from '$lib/gen'
import { deepEqual } from 'fast-equals'
import { flushAllPendingEditorChanges } from '../pendingEditorFlush'
import {
	describeStepChange,
	stepDifferences,
	reviewedStep,
	reviewScope,
	settingsForDiff
} from './stepReview'
import { applyFlowField, flowFieldChanges, reviewFieldLabel } from './flowReviewFields'
import type { ModuleActionInfo } from './flowDiff'
import {
	buildFlowTimeline,
	insertModuleIntoFlow,
	locationsEqual,
	DUPLICATE_MODULE_PREFIX,
	NEW_MODULE_PREFIX
} from './flowDiff'
import { findModuleInFlow, findModuleParent, removeFlowModule, replaceFlowModule } from './flowTree'
import { refreshStateStore } from '$lib/svelte5Utils.svelte'
import type { StateStore } from '$lib/utils'
import { SPECIAL_MODULE_IDS } from '../copilot/chat/shared'

export type FlowDiffManager = ReturnType<typeof createFlowDiffManager>

type ProposedFlow = {
	store: StateStore<ExtendedOpenFlow>
	flow: ExtendedOpenFlow
	edited: string[]
	revised: string[]
}

// Accepting a change edits the comparison baseline, not the draft. Ordinary flow history
// cannot reopen those decisions. Only a rejection also needs to restore draft contents.
type ReviewCheckpoint = {
	undoTitle: string
	baseline: ExtendedOpenFlow
	proposal: ProposedFlow | undefined
	restore?: {
		store: StateStore<ExtendedOpenFlow>
		before: ExtendedOpenFlow
		after: ExtendedOpenFlow
	}
}

/**
 * Options for computing diff
 */
export type ComputeDiffOptions = {
	/** Mark all changes as pending (requiring user approval) */
	markAsPending?: boolean
	/** Mark removed modules as shadowed instead of removed (for visualization) */
	markRemovedAsShadowed?: boolean
}

/**
 * Creates a flow diff manager instance
 */
function createSkeletonModule(module: FlowModule): FlowModule {
	const clone = JSON.parse(JSON.stringify(module))
	if (clone.value.type === 'forloopflow' || clone.value.type === 'whileloopflow') {
		clone.value.modules = []
	} else if (clone.value.type === 'branchone') {
		clone.value.default = []
		clone.value.branches.forEach((b: any) => (b.modules = []))
	} else if (clone.value.type === 'branchall') {
		clone.value.branches.forEach((b: any) => (b.modules = []))
	} else if (clone.value.type === 'aiagent') {
		clone.value.tools = (clone.value.tools ?? []).filter(
			(t: any) => t.value?.tool_type && t.value.tool_type !== 'flowmodule'
		)
	}
	return clone
}

export function createFlowDiffManager({ testMode = false } = {}) {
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

	// State: whether to allow accepting/rejecting changes to the flow
	let editMode = $state(false)

	// State: module actions tracking changes (added/modified/removed/shadowed)
	let moduleActions = $state<Record<string, ModuleActionInfo>>({})
	let proposal = $state.raw<ProposedFlow>()
	let checkpoint = $state.raw<ReviewCheckpoint>()

	let comparisonId = $state<string>()

	// Derived: whether there are any pending changes
	const hasPendingChanges = $derived(Object.values(moduleActions).some((info) => info.pending))
	// The graph supplies only modules to setCurrentFlow. Read settings from the actual draft.
	const flowFields = $derived(
		proposal && beforeFlow ? flowFieldChanges(beforeFlow.value, proposal.store.val.value) : {}
	)
	const canUndoReview = $derived(
		!!checkpoint &&
			(!checkpoint.restore || deepEqual(checkpoint.restore.store.val, checkpoint.restore.after))
	)

	// Auto-compute diff when beforeFlow or currentFlow changes
	$effect(() => {
		if (beforeFlow && currentFlow) {
			const timeline = buildFlowTimeline(beforeFlow.value, currentFlow, {
				markRemovedAsShadowed: markRemovedAsShadowed,
				markAsPending: editMode
			})

			// Store the merged flow for rendering
			mergedFlow = timeline.mergedFlow

			// Update module actions
			const newActions = { ...timeline.afterActions }
			if (editMode) {
				// A parent's deep diff includes its children. Only show an independent control
				// when there is also something to decide about the parent itself.
				for (const [id, info] of Object.entries(newActions)) {
					if (info.action !== 'modified') continue
					const before = findModuleInFlow(beforeFlow.value, id)
					const after = findModuleInFlow(currentFlow, id)
					if (before && after && deepEqual(before, reviewedStep(after, before)))
						delete newActions[id]
				}
				for (const id of Object.keys(flowFields)) {
					newActions[id] = { action: 'modified', pending: true }
				}
			}

			// Check for input schema changes
			if (
				(proposal || (beforeFlow.schema && currentInputSchema)) &&
				!deepEqual(beforeFlow.schema, currentInputSchema)
			) {
				newActions[SPECIAL_MODULE_IDS.INPUT] = {
					action: 'modified',
					pending: editMode
				}
			}

			updateModuleActions(newActions)

			// If no more actions, clear the snapshot (exit diff mode)
			if (Object.keys(newActions).length === 0 && !testMode) {
				clearSnapshot(true)
			}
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
		checkpoint = undefined
		proposal = undefined
		beforeFlow = flow
	}

	function scopeOf(id: string) {
		const { before, after } = comparedModules(id)
		return reviewScope(before ?? null, after ?? null)
	}

	function isManuallyEdited(id: string): boolean {
		if (!proposal || !currentFlow) return false
		if (id.startsWith(DUPLICATE_MODULE_PREFIX)) id = id.slice(DUPLICATE_MODULE_PREFIX.length)
		if (proposal.edited.includes(id)) return true
		if (reviewFieldLabel(id))
			return !!flowFieldChanges(proposal.flow.value, proposal.store.val.value)[id]
		if (id === SPECIAL_MODULE_IDS.INPUT) return !deepEqual(proposal.flow.schema, currentInputSchema)
		const proposed = findModuleInFlow(proposal.flow.value, id)
		const live = findModuleInFlow(currentFlow, id)
		if (!proposed || !live) return proposed !== live
		return !deepEqual(proposed, scopeOf(id) === 'settings' ? reviewedStep(live, proposed) : live)
	}

	function revisedByAi(id: string): boolean {
		return !!proposal?.revised.includes(id) && !isManuallyEdited(id)
	}

	/** Capture the proposal at the write boundary, before later form or code edits. */
	function beginAiEdit(flowStore: StateStore<ExtendedOpenFlow>) {
		comparisonId = undefined
		flushAllPendingEditorChanges()
		if (!beforeFlow) beforeFlow = $state.snapshot(flowStore.val)
		editMode = true
		checkpoint = undefined
		const edited = Object.keys(moduleActions).filter(isManuallyEdited)
		const corrections = edited.length ? $state.snapshot(flowStore.val) : undefined
		const revised =
			proposal?.revised.filter((id) => moduleActions[id] && !edited.includes(id)) ?? []
		return () => {
			// A follow-up can replace a correction, even with the original value. Compare that
			// change against the corrected version so Reject restores it. Other edits stay pending.
			if (corrections) {
				const fields = flowFieldChanges(corrections.value, flowStore.val.value)
				for (const id of edited) {
					const previous = findModuleInFlow(corrections.value, id)
					const next = findModuleInFlow(flowStore.val.value, id)
					const unchanged =
						id === SPECIAL_MODULE_IDS.INPUT
							? deepEqual(corrections.schema, flowStore.val.schema)
							: reviewFieldLabel(id)
								? !fields[id]
								: deepEqual(previous, previous && next ? reviewedStep(next, previous) : next)
					if (unchanged) continue
					accept(id, false, corrections)
					revised.push(id)
				}
			}
			currentFlow = flowStore.val.value
			currentInputSchema = flowStore.val.schema
			proposal = {
				store: flowStore,
				flow: $state.snapshot(flowStore.val),
				edited: edited.filter((id) => !revised.includes(id)),
				revised
			}
		}
	}

	function review(
		flowStore: StateStore<ExtendedOpenFlow> | undefined,
		decision: 'Keep' | 'Reject',
		apply: () => void,
		id?: string
	) {
		if (!flowStore || !beforeFlow || !editMode) {
			apply()
			return
		}
		flushAllPendingEditorChanges()
		currentFlow = flowStore.val.value
		currentInputSchema = flowStore.val.schema
		const baseline = $state.snapshot(beforeFlow)
		const draft = decision === 'Reject' ? $state.snapshot(flowStore.val) : undefined
		const undoTitle = id
			? `Undo “${decision}” for ${comparedModules(id).name}`
			: decision === 'Keep'
				? 'Undo keeping all changes'
				: 'Undo rejecting AI changes'
		apply()
		if (draft && deepEqual(draft, flowStore.val)) return
		checkpoint = {
			undoTitle,
			baseline,
			proposal,
			restore: draft && { store: flowStore, before: draft, after: $state.snapshot(flowStore.val) }
		}
	}

	function undoReview(flowStore: StateStore<ExtendedOpenFlow>) {
		flushAllPendingEditorChanges()
		if (!checkpoint || !canUndoReview) return
		const { baseline, proposal: previous, restore } = checkpoint
		if (restore) {
			if (restore.store !== flowStore) return
			flowStore.val = restore.before
		}
		checkpoint = undefined
		beforeFlow = baseline
		proposal = previous
		currentFlow = flowStore.val.value
		currentInputSchema = flowStore.val.schema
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
	 * Set whether to edit the flow
	 */
	function setEditMode(value: boolean) {
		editMode = value
	}

	/**
	 * Clear the snapshot and all module actions
	 */
	function clearSnapshot(keepUndo = false) {
		comparisonId = undefined
		if (!keepUndo) checkpoint = undefined
		proposal = undefined
		beforeFlow = undefined
		currentFlow = undefined
		mergedFlow = undefined
		currentInputSchema = undefined
		updateModuleActions({})
	}

	/**
	 * Set module actions directly (useful when actions are computed elsewhere)
	 */
	function setModuleActions(actions: Record<string, ModuleActionInfo>) {
		updateModuleActions(actions)
	}

	/**
	 * Internal helper to delete a module from a flow object
	 * Returns true if the module was found and deleted, false otherwise
	 */
	function deleteModuleInternal(id: string, flow: ExtendedOpenFlow): boolean {
		return removeFlowModule(flow.value, id) !== null
	}

	/**
	 * Helper to delete a module from the flow
	 * Returns true if the module was found and deleted, false otherwise
	 */
	function deleteModuleFromFlow(
		id: string,
		flowStore: StateStore<ExtendedOpenFlow>,
		selectNextIdFn?: (id: string) => void
	): boolean {
		selectNextIdFn?.(id)
		const deleted = deleteModuleInternal(id, flowStore.val)
		if (deleted) {
			refreshStateStore(flowStore)
		}
		return deleted
	}

	/**
	 * Accept a module action (keep the changes)
	 * Removes the action from tracking after acceptance
	 */
	function acceptModule(id: string, flowStore?: StateStore<ExtendedOpenFlow>) {
		if (!moduleActions[id]) return
		review(flowStore, 'Keep', () => accept(id), id)
	}

	function accept(id: string, asSkeleton = false, source?: ExtendedOpenFlow) {
		const flow = source?.value ?? currentFlow
		if (!beforeFlow || !flow) {
			console.warn('Cannot accept module without beforeFlow and currentFlow snapshots')
			return
		}

		const info = moduleActions[id]
		if (!info) return

		const actualId = id.startsWith(DUPLICATE_MODULE_PREFIX)
			? id.substring(DUPLICATE_MODULE_PREFIX.length)
			: id

		if (reviewFieldLabel(id)) {
			applyFlowField(
				id,
				$state.snapshot(source?.value ?? proposal?.store.val.value ?? flow),
				beforeFlow.value
			)
		} else if (id === SPECIAL_MODULE_IDS.INPUT) {
			beforeFlow.schema = $state.snapshot(source ? source.schema : currentInputSchema)
		} else if (info.action === 'removed') {
			// Removed in after: Remove from beforeFlow
			deleteModuleInternal(actualId, beforeFlow)
		} else if (info.action === 'added') {
			// Added in after: Add to beforeFlow

			// Check if parent exists in beforeFlow; if not, recursively accept parent first.
			const parentLoc = findModuleParent(flow, actualId)
			if (
				parentLoc &&
				parentLoc.type !== 'root' &&
				parentLoc.type !== 'failure' &&
				parentLoc.type !== 'preprocessor'
			) {
				const parentInBefore = findModuleInFlow(beforeFlow.value, parentLoc.parentId) ?? undefined
				if (!parentInBefore) {
					// Parent is missing in beforeFlow. It must be pending acceptance.
					// Accept as skeleton to avoid auto-accepting all siblings.
					accept(parentLoc.parentId, true, source)
				}
			}

			const module = findModuleInFlow(flow, actualId)
			if (!module) return
			const next = $state.snapshot(asSkeleton ? createSkeletonModule(module) : module)
			const existing = findModuleInFlow(beforeFlow.value, actualId)
			if (existing && locationsEqual(findModuleParent(beforeFlow.value, actualId), parentLoc)) {
				replaceFlowModule(existing, next)
			} else {
				// A move must not leave two steps with the same id in the next comparison.
				if (existing) deleteModuleInternal(actualId, beforeFlow)
				insertModuleIntoFlow(beforeFlow.value, next, flow, actualId)
			}
		} else if (info.action === 'modified') {
			// Modified: Apply modifications to beforeFlow module
			const beforeModule = findModuleInFlow(beforeFlow.value, actualId) ?? undefined
			const afterModule = findModuleInFlow(flow, actualId) ?? undefined

			if (beforeModule && afterModule) {
				replaceFlowModule(beforeModule, $state.snapshot(reviewedStep(afterModule, beforeModule)))
			}
		}
	}

	/**
	 * Reject a module action (revert the changes)
	 * Removes the action from tracking after rejection
	 */
	function rejectModule(id: string, flowStore?: StateStore<ExtendedOpenFlow>) {
		if (!moduleActions[id]) return
		review(flowStore, 'Reject', () => reject(id, flowStore), id)
	}

	function reject(id: string, flowStore?: StateStore<ExtendedOpenFlow>) {
		if (!beforeFlow) {
			throw new Error('Cannot reject module without a beforeFlow snapshot')
		}

		const actualId = id.startsWith(DUPLICATE_MODULE_PREFIX)
			? id.substring(DUPLICATE_MODULE_PREFIX.length)
			: id
		const info = moduleActions[id]

		if (!info) return

		// Only perform revert operations if flowStore is provided
		if (flowStore) {
			if (reviewFieldLabel(id)) {
				applyFlowField(id, $state.snapshot(beforeFlow.value), flowStore.val.value)
				refreshStateStore(flowStore)
			} else if (id === SPECIAL_MODULE_IDS.INPUT) {
				flowStore.val.schema = $state.snapshot(beforeFlow.schema)
				currentInputSchema = flowStore.val.schema
			} else if (info.action === 'added') {
				// Added in after: Remove from flowStore (currentFlow)
				// deleteModuleFromFlow handles the case where the module was already deleted (e.g., with its parent)
				deleteModuleFromFlow(actualId, flowStore)
			} else if (info.action === 'removed') {
				// Removed in after: Restore to flowStore (currentFlow)
				// Source from beforeFlow
				const oldModule = findModuleInFlow(beforeFlow.value, actualId) ?? undefined
				if (oldModule) {
					// For type changes (old__ prefix), rename the new module to avoid ID conflict
					if (id.startsWith(DUPLICATE_MODULE_PREFIX)) {
						const existingNew = findModuleInFlow(flowStore.val.value, actualId) ?? undefined
						if (existingNew) {
							existingNew.id = `${NEW_MODULE_PREFIX}${actualId}`
						}
					}
					insertModuleIntoFlow(
						flowStore.val.value,
						$state.snapshot(oldModule),
						beforeFlow.value,
						actualId
					)
				}
				refreshStateStore(flowStore)
			} else if (info.action === 'modified') {
				// Modified: Revert modifications in flowStore (currentFlow)
				const oldModule = findModuleInFlow(beforeFlow.value, actualId) ?? undefined
				const newModule = findModuleInFlow(flowStore.val.value, actualId) ?? undefined

				if (oldModule && newModule) {
					replaceFlowModule(newModule, $state.snapshot(reviewedStep(oldModule, newModule)))
				}
				refreshStateStore(flowStore)
			}

			currentFlow = flowStore.val.value
		}

		// Note: The $effect will automatically recompute the diff, clearing the action
		// since flowStore (currentFlow) now matches beforeFlow for this module.
	}

	/**
	 * Accept all pending module actions
	 */
	function acceptAll(flowStore?: StateStore<ExtendedOpenFlow>) {
		if (!hasPendingChanges) return
		review(flowStore, 'Keep', () => {
			// Remove an old position or type before accepting its replacement.
			for (const id of Object.keys(moduleActions).reverse()) {
				if (moduleActions[id]?.pending) accept(id)
			}
		})
	}

	/**
	 * Reject all pending module actions (in reverse order for nested modules)
	 */
	function rejectAll(flowStore?: StateStore<ExtendedOpenFlow>) {
		if (!hasPendingChanges) return false
		let preserved = false
		review(flowStore, 'Reject', () => {
			// Decide which steps to keep before restoring any of their siblings.
			const pending = Object.keys(moduleActions).filter((id) => moduleActions[id].pending)
			const ids = pending.filter((id) => !isManuallyEdited(id))
			preserved = ids.length < pending.length
			// Remove proposed copies before restoring the originals with those same ids.
			for (const id of ids.reverse()) {
				if (moduleActions[id].action === 'added') reject(id, flowStore)
			}
			for (const id of ids) {
				if (moduleActions[id].action !== 'added') reject(id, flowStore)
			}
		})
		return preserved
	}

	/**
	 * Revert the entire flow to the snapshot
	 * @param flowStore - The flow store to update
	 * @param snapshot - Optional specific snapshot to revert to (defaults to beforeFlow)
	 */
	function revertToSnapshot(flowStore: StateStore<ExtendedOpenFlow>, snapshot?: ExtendedOpenFlow) {
		const targetSnapshot = snapshot ?? beforeFlow
		if (!targetSnapshot) return

		flowStore.val = targetSnapshot
		refreshStateStore(flowStore)
		clearSnapshot()
	}

	function comparedModules(id: string) {
		const action = moduleActions[id]?.action
		const oldId = id.startsWith(DUPLICATE_MODULE_PREFIX)
			? id.slice(DUPLICATE_MODULE_PREFIX.length)
			: id
		const before =
			beforeFlow && action !== 'added' ? findModuleInFlow(beforeFlow.value, oldId) : undefined
		const after =
			currentFlow && action !== 'removed' ? findModuleInFlow(currentFlow, id) : undefined
		const label = oldId.startsWith(NEW_MODULE_PREFIX)
			? oldId.slice(NEW_MODULE_PREFIX.length)
			: oldId
		const name =
			reviewFieldLabel(id) ??
			(id === SPECIAL_MODULE_IDS.INPUT
				? 'Flow inputs'
				: (after ?? before)?.summary || `Step ${label}`)
		return { before, after, label, name }
	}

	function showModuleDiff(id?: string) {
		if (id && editMode) flushAllPendingEditorChanges()
		comparisonId = id
	}

	function moduleDiff(id: string) {
		if (!beforeFlow || !moduleActions[id]) return
		const field = flowFields[id]
		if (field)
			return {
				title: reviewFieldLabel(id)!,
				editId: undefined,
				description: field.description,
				original: field.original,
				current: field.current,
				focus: undefined
			}
		if (id === SPECIAL_MODULE_IDS.INPUT)
			return {
				title: 'Flow inputs',
				editId: id,
				description: 'Changes to the input form',
				original: { schema: beforeFlow.schema ?? {} },
				current: { schema: currentInputSchema ?? {} },
				focus: undefined
			}
		const { before, after, name } = comparedModules(id)
		if (!before && !after) return
		const scope = moduleActions[id].pending && reviewScope(before ?? null, after ?? null)
		const original = scope === 'settings' && before ? settingsForDiff(before) : before
		const current = scope === 'settings' && after ? settingsForDiff(after) : after
		const focus = before && after ? stepDifferences(before, after, scope === 'settings') : undefined
		return {
			title: name,
			editId: after?.id,
			description: [
				!before
					? 'Added step'
					: !after
						? 'Removed step'
						: focus
							? ''
							: describeStepChange(before, after),
				scope === 'settings'
					? 'Settings only. Review nested steps separately.'
					: scope === 'subtree'
						? 'Includes nested steps'
						: '',
				isManuallyEdited(id)
					? 'Edited by you'
					: proposal?.revised.includes(id)
						? 'AI revised your edit'
						: ''
			]
				.filter(Boolean)
				.join(' · '),
			original: original ?? {},
			current: current ?? {},
			focus
		}
	}

	return {
		// State accessors
		get beforeFlow() {
			return beforeFlow
		},
		get currentFlow() {
			return currentFlow
		},
		get mergedFlow() {
			return mergedFlow
		},
		get moduleActions() {
			return moduleActions
		},
		get flowFields() {
			return flowFields
		},
		get hasPendingChanges() {
			return hasPendingChanges
		},
		get canUndoReview() {
			return canUndoReview
		},
		get undoReviewTitle() {
			return checkpoint?.undoTitle
		},
		get currentInputSchema() {
			return currentInputSchema
		},
		get editModeEnabled() {
			return editMode
		},

		// Snapshot management
		setBeforeFlow,
		setCurrentFlow,
		setCurrentInputSchema,
		setMarkRemovedAsShadowed,
		setEditMode,
		clearSnapshot,
		beginAiEdit,
		isManuallyEdited,
		revisedByAi,
		reviewScope: scopeOf,
		undoReview,

		// Module actions management
		setModuleActions,

		// Accept/reject operations
		acceptModule,
		rejectModule,
		acceptAll,
		rejectAll,
		revertToSnapshot,

		get comparisonId() {
			return comparisonId && moduleActions[comparisonId] ? comparisonId : undefined
		},
		moduleDiff,
		showModuleDiff
	}
}
