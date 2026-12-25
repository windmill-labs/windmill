import { type AiSandbox } from '$lib/components/aiSandboxes'
import type { FlowModule, OpenFlow, PathScript, RawScript, Script } from '$lib/gen'
import { type Edge } from '@xyflow/svelte'
import type { Snippet } from 'svelte'
import { getAllModules, getDependeeAndDependentComponents } from '../flows/flowExplorer'
import { dfsByModule } from '../flows/previousResults'
import { defaultIfEmptyString } from '$lib/utils'
import type { GraphModuleState } from './model'
import type { SelectIntentOptions } from './selectionUtils.svelte'
import { getFlowModuleAssets, type AssetWithAltAccessType } from '../assets/lib'
import { assetDisplaysAsOutputInFlowGraph } from './renderers/nodes/AssetNode.svelte'
import type { ModulesTestStates, ModuleTestState } from '../modulesTest.svelte'
import type { ModuleActionInfo } from '$lib/components/flows/flowDiff'
import {
	type FlowStructureNode,
	collectLeafIds,
	findInsertIndexByNodeId,
	buildStructureTree
} from './flowStructure'
import { groupKey, type FlowGroup } from './groupEditor.svelte'
import { computeGroupModuleIds } from './groupDetectionUtils'

export type InsertKind =
	| 'script'
	| 'forloop'
	| 'whileloop'
	| 'branchone'
	| 'branchall'
	| 'trycatch'
	| 'flow'
	| 'trigger'
	| 'approval'
	| 'end'
	| 'aiagent'
	| 'aidecision'
	| 'mcpTool'
	| 'websearchTool'
	| 'questionTool'
	| 'aiAgentTool'
	| 'aiDecisionTool'

export type InlineScript = {
	language: RawScript['language']
	kind: Script['kind']
	subkind: 'pgsql' | 'flow' | AiSandbox
	summary?: string
	instructions?: string
}

export type OnSelectedIteration = (
	detail:
		| { id: string; index: number; manuallySet: true; moduleId: string }
		| { manuallySet: false; moduleId: string }
) => void

export type GraphEventHandlers = {
	insert: (detail: {
		agentId?: string
		sourceId?: string
		targetId?: string
		branch?: { rootId: string; branch: number }
		index: number
		kind?: string
		inlineScript?: InlineScript
		script?: PathScript
		flow?: { path: string; summary: string }
		/** Saved `ai_agent` resource the inserted agent step links to, for `kind: 'aiagent'`. */
		agentPath?: string
		isPreprocessor?: boolean
	}) => void
	deleteBranch: (detail: { id: string; index: number }, label: string) => void
	select: (mod: string | FlowModule, opts?: SelectIntentOptions) => void
	delete: (detail: { id: string }, label: string) => void
	/** Drop a node that only mirrors run state (the error handler marker). Never edits the flow. */
	dismissRunNode: (id: string) => void
	newBranch: (id: string) => void
	move: (detail: { id: string }) => void
	duplicate: (detail: { id: string }) => void
	selectedIteration: OnSelectedIteration
	changeId: (newId: string) => void
	simplifyFlow: (b: boolean) => void
	expandSubflow: (id: string, path: string) => void
	minimizeSubflow: (id: string) => void
	expandGroup: (groupId: string) => void
	updateMock: (detail: { mock: FlowModule['mock']; id: string }) => void
	testUpTo: (id: string) => void
	editInput: (moduleId: string, key: string) => void
	testFlow: () => void
	cancelTestFlow: () => void
	openPreview: () => void
	hideJobStatus: () => void
}

export type SimplifiableFlow = { simplifiedFlow: boolean }

export type ExpandedSubflow = {
	modules: FlowModule[]
	groups?: FlowGroup[]
	failureModule?: FlowModule
}

export function expandedSubflowOf(flow: OpenFlow): ExpandedSubflow {
	return {
		modules: flow.value.modules,
		groups: flow.value.groups,
		failureModule: flow.value.failure_module
	}
}

/**
 * A group of the expansion `expansionId` (an `expandedSubflows` key), its ends named by their
 * graph node ids: the same subflow can be expanded at several steps, and its groups must not
 * share a `groupKey` across them.
 */
export function expandedSubflowGroup<G extends { start_id: string; end_id: string }>(
	expansionId: string,
	g: G
): G {
	const p = 'subflow:' + expansionId.replace(/^subflow:/, '') + ':'
	return { ...g, start_id: p + g.start_id, end_id: p + g.end_id }
}

export function buildPrefix(prefix: string | undefined, id: string): string {
	return (prefix ?? '') + id + ':'
}

export type NodeLayout = {
	id: string
	parentIds?: string[]
	data: {}
	selectable?: boolean
	focusable?: boolean
} & FlowNode

export type FlowNode =
	| InputN
	| ModuleN
	| BranchAllStartN
	| BranchAllEndN
	| ForLoopEndN
	| ForLoopStartN
	| ResultN
	| WhileLoopStartN
	| WhileLoopEndN
	| BranchOneStartN
	| BranchOneEndN
	| SubflowBoundN
	| NoBranchN
	| TriggerN
	| AssetN
	| AssetsOverflowedN
	| AiToolN
	| NewAiToolN
	| CollapsedGroupN
	| GroupHeadN
	| GroupEndN
	| FailureModuleN

export type InputN = {
	type: 'input2'
	data: {
		eventHandlers: GraphEventHandlers
		hasPreprocessor: boolean
		insertable: boolean
		disableAi: boolean
		cache: boolean
		earlyStop: boolean
		editMode: boolean
		isRunning: boolean
		individualStepTests: boolean
		showJobStatus: boolean
		flowHasChanged: boolean
		chatInputEnabled: boolean
		moduleAction?: ModuleActionInfo
		assets?: AssetWithAltAccessType[] | undefined
	}
}

export type ModuleN = {
	type: 'module'
	data: {
		module: FlowModule
		id: string
		parentIds: string[]
		eventHandlers: GraphEventHandlers
		testModuleState: ModuleTestState | undefined
		insertable: boolean
		editMode: boolean
		isOwner: boolean
		assets: AssetWithAltAccessType[] | undefined
		moduleAction: ModuleActionInfo | undefined
		isErrorHandler?: boolean
		/** A loop whose iterations may have run an error handler: its flow has one (each iteration
		 * runs a copy), or a subflow step sits inside it. */
		mayRunErrorHandler?: boolean
	}
}

/** The error handler as it appears in the editor graph once a run triggered it: an inert
 * marker of where the handler fired, not an editable step of the flow structure. */
export type FailureModuleN = {
	type: 'failureModule'
	data: {
		id: string
		module: FlowModule
		eventHandlers: GraphEventHandlers
	}
}

export type BranchAllStartN = {
	type: 'branchAllStart'
	data: {
		label: string
		id: string
		branchIndex: number
		eventHandlers: GraphEventHandlers
		insertable: boolean
		branchOne: boolean
	}
}

export type BranchAllEndN = {
	type: 'branchAllEnd'
	data: {
		id: string
		eventHandlers: GraphEventHandlers
	}
}

export type ForLoopEndN = {
	type: 'forLoopEnd'
	data: {
		id: string
		eventHandlers: GraphEventHandlers
		simplifiedTriggerView: boolean
	}
}

export type ForLoopStartN = {
	type: 'forLoopStart'
	data: {
		id: string
		eventHandlers: GraphEventHandlers
		selectedId: string | undefined
		editMode: boolean
		simplifiedTriggerView: boolean
		module: FlowModule
	}
}

export type ResultN = {
	type: 'result'
	data: {
		success: boolean | undefined
		eventHandlers: GraphEventHandlers
		editMode: boolean
		showJobStatus: boolean
	}
}

export type WhileLoopStartN = {
	type: 'whileLoopStart'
	data: {
		eventHandlers: GraphEventHandlers
	}
}

export type WhileLoopEndN = {
	type: 'whileLoopEnd'
	data: {}
}

export type BranchOneStartN = {
	type: 'branchOneStart'
	data: {
		id: string
		eventHandlers: GraphEventHandlers
		selected: boolean
		insertable: boolean
		label: string
		preLabel: string | undefined
		branchIndex: number
		modules: FlowModule[]
		/** The `try` lane of a try/catch step. */
		isTry?: boolean
	}
}

export type BranchOneEndN = {
	type: 'branchOneEnd'
	data: {
		id: string
		label?: string
		eventHandlers: GraphEventHandlers
	}
}

export type SubflowBoundN = {
	type: 'subflowBound'
	data: {
		id: string
		eventHandlers: GraphEventHandlers
		label: string
		preLabel: string | undefined
		subflowId: string
		selected: boolean
		wrapperWidth?: number
	}
}

export type NoBranchN = {
	type: 'noBranch'
	data: {
		id: string
		eventHandlers: GraphEventHandlers
		branchOne: boolean
		label: string
		branchIndex: number
	}
}

export type TriggerN = {
	type: 'trigger'
	data: {
		content?: Snippet
		simplifiableFlow: SimplifiableFlow | undefined
		path: string
		newFlow: boolean
		isEditor: boolean
		eventHandlers: GraphEventHandlers
		disableAi: boolean
	}
}

export type AssetN = {
	type: 'asset'
	data: {
		asset: AssetWithAltAccessType
		displayedAccessType: 'r' | 'w'
	}
}

export type AssetsOverflowedN = {
	type: 'assetsOverflowed'
	data: {
		overflowedAssets: AssetWithAltAccessType[]
		displayedAccessType: 'r' | 'w'
	}
}

export type AiToolN = {
	type: 'aiTool'
	data: {
		tool: string
		type?: string
		nameError?: string
		eventHandlers: GraphEventHandlers
		moduleId: string
		/** An MCP tool's server, which its calls are keyed to. */
		resourcePath?: string
		/** The agent step this tool hangs off. The editor draws the declared tools, whose ids the
		 * run's per-call state is not keyed by, so the node needs its agent to find its calls. */
		agentModuleId: string
		// Set on a linked agent's display-only tools: clicking selects this module (the agent step)
		// instead of the tool, whose resource-owned id is not flow-unique.
		selectTarget?: string
		insertable: boolean
		// Tool of a linked agent: its inputs are editable but its structure comes from the resource,
		// so it can't be deleted here.
		readOnly?: boolean
	}
}

export type NewAiToolN = {
	type: 'newAiTool'
	data: {
		eventHandlers: GraphEventHandlers
		agentModuleId: string
	}
}

export type CollapsedGroupN = {
	type: 'collapsedGroup'
	data: {
		groupId: string
		summary: string | undefined
		note: string | undefined
		color: string | undefined
		autocollapse: boolean | undefined
		stepCount: number
		modules: FlowModule[]
		isOwner: boolean
		showNotes: boolean
		editMode: boolean
		eventHandlers: GraphEventHandlers
	}
}

export type GroupHeadN = {
	type: 'groupHead'
	data: {
		groupId: string
		summary: string | undefined
		note: string | undefined
		color: string | undefined
		autocollapse: boolean | undefined
		editMode: boolean
		showNotes: boolean
		eventHandlers: GraphEventHandlers
		wrapperWidth?: number
	}
}

export type GroupEndN = {
	type: 'groupEnd'
	data: {
		groupId: string
	}
}

export function topologicalSort(
	nodes: { id: string; parentIds?: string[] }[]
): { id: string; parentIds?: string[] }[] {
	const nodeMap = new Map(nodes.map((n) => [n.id, n]))
	const result: { id: string; parentIds?: string[] }[] = []
	const visited = new Set<string>()

	function visit(id: string): void {
		if (visited.has(id)) return
		visited.add(id)

		// A parent id with no node is a bug in whoever built the graph, but the whole editor
		// unmounts if this throws, so warn and let the rest of the graph render.
		const node = nodeMap.get(id)
		if (!node) {
			console.warn('Edge to a node that does not exist: ', id)
			return
		}
		node.parentIds?.forEach(visit)
		result.push(node)
	}

	nodes.forEach((n) => visit(n.id))
	return result.reverse()
}

export function graphBuilder(
	structureTree: FlowStructureNode[],
	modules: FlowModule[] | undefined,
	extra: {
		disableAi: boolean
		insertable: boolean
		// Only for the parts of the graph's shape a run decides: which loop iteration is
		// expanded and where the error-handler marker attaches. Everything a step merely
		// displays comes from FlowRunStatus, never from here.
		flowModuleStates: Record<string, GraphModuleState> | undefined
		testModuleStates: ModulesTestStates | undefined
		moduleActions?: Record<string, ModuleActionInfo>
		selectedId: string | undefined
		path: string | undefined
		newFlow: boolean
		cache: boolean
		earlyStop: boolean
		editMode: boolean
		isOwner: boolean
		isRunning: boolean
		individualStepTests: boolean
		showJobStatus: boolean
		flowHasChanged: boolean
		chatInputEnabled: boolean
		triggerContent?: Snippet
		additionalAssetsMap?: Record<string, AssetWithAltAccessType[]>
	},
	failureModule: FlowModule | undefined,
	preprocessorModule: FlowModule | undefined,
	eventHandlers: GraphEventHandlers,
	success: boolean | undefined,
	useDataflow: boolean | undefined,
	selectedId: string | undefined,
	simplifiableFlow: SimplifiableFlow | undefined,
	flowPathForTriggerNode: string | undefined,
	expandedSubflows: Record<string, ExpandedSubflow>,
	showNotes: boolean,
	collapsedGroupIds: Set<string>
): {
	nodes: { [key: string]: NodeLayout }
	edges: Edge[]
	error?: string | undefined
} {
	console.debug('Building graph')

	try {
		if (!modules) {
			return { nodes: {}, edges: [] }
		}

		const nodes: NodeLayout[] = []
		const edges: Edge[] = []

		// Lookup map from module ID to the original reactive FlowModule objects.
		const moduleMap = new Map<string, FlowModule>()
		for (const m of getAllModules(modules, failureModule)) {
			moduleMap.set(m.id, m)
		}

		// Node id prefix of each flow drawn ('' for this one, `subflow:<path>:` for an expanded
		// subflow) → its error handler, for the markers of the handlers that ran.
		const failureModulesByPrefix: Record<string, FlowModule> = {}
		if (failureModule) {
			failureModulesByPrefix[''] = failureModule
		}

		function addNode(module: FlowModule, extraData?: Record<string, any>) {
			const duplicated = nodes.find((n) => n.id === module.id)
			if (duplicated) {
				console.log('Duplicated node detected: ', module, duplicated)
				throw new Error(`Duplicated node detected: ${module.id}`)
			}

			nodes.push({
				id: module.id,
				data: {
					module: module,
					id: module.id,
					parentIds: [],
					eventHandlers: eventHandlers,
					testModuleState: extra.testModuleStates?.states?.[module.id],
					insertable: extra.insertable && !module.id.startsWith('subflow:'),
					editMode: extra.editMode,
					isOwner: extra.isOwner,
					assets: getFlowModuleAssets(module, extra.additionalAssetsMap),
					moduleAction: extra.moduleActions?.[module.id],
					...extraData
				},
				type: 'module',
				selectable: true
			})

			return module.id
		}

		// In the editor the error handler is configured from its own header button, so its graph node
		// is only a marker of the last run: inert, dismissable, and never selectable. Everywhere else
		// (run view, viewers) it stays a regular step card.
		function loopMayRunErrorHandler(module: FlowModule, prefix: string | undefined) {
			const body = 'modules' in module.value ? module.value.modules : []
			return (
				!!failureModulesByPrefix[prefix == undefined ? '' : 'subflow:' + prefix] ||
				getAllModules(body).some((m) => m.value.type === 'flow')
			)
		}

		function addFailureNode(module: FlowModule) {
			if (!extra.editMode) {
				return addNode(module, { isErrorHandler: true })
			}

			nodes.push({
				id: module.id,
				data: {
					id: module.id,
					module,
					eventHandlers: eventHandlers
				},
				type: 'failureModule',
				selectable: false
			})

			return module.id
		}

		// TODO : Do better than this
		const nodeIdsWithOutputAssets = new Set(
			getAllModules(modules)
				.filter((m) =>
					getFlowModuleAssets(m, extra.additionalAssetsMap)?.some(assetDisplaysAsOutputInFlowGraph)
				)
				.map((m) => m.id)
		)

		const parents: { [key: string]: string[] } = {}
		const handlerTargets: Record<string, string> = {}

		//
		function detectCycle(nodeId: string, visited: Set<string>, currentPath: Set<string>): boolean {
			// If the node hasn't been visited yet
			if (!visited.has(nodeId)) {
				visited.add(nodeId)
				currentPath.add(nodeId)

				// If the current node has parent nodes
				if (parents[nodeId]) {
					// Check each parent node
					// Nodes can have multiple parents: the node that gathers the result for branches or loops for instance
					for (const parentNode of parents[nodeId]) {
						// If the parentNode hasn't been visited and a cycle is detected in its path
						if (!visited.has(parentNode) && detectCycle(parentNode, visited, currentPath)) {
							return true // Cycle detected
						}
						// If the parentNode is already in the current path, it's a cycle
						else if (currentPath.has(parentNode)) {
							return true // Cycle detected
						}
					}
				}
			}
			// Remove the node from the current path as we're done processing it
			currentPath.delete(nodeId)
			// No cycle detected for this path
			return false
		}

		function addEdge(
			sourceId: string,
			targetId: string,
			branch: { rootId: string; branch: number } | undefined,
			prefix: string | undefined,
			options?: {
				disableInsert?: boolean
				customId?: string
				type?: string
				subModules?: FlowModule[]
				currentItems?: FlowStructureNode[]
				disableMoveIds?: string[]
				handler?: true
			}
		) {
			parents[targetId] = [...(parents[targetId] ?? []), sourceId]

			let index: number
			if (options?.currentItems) {
				index = findInsertIndexByNodeId(options.currentItems, targetId)
			} else {
				const mods = options?.subModules ?? modules
				const found = mods?.findIndex((m) => m.id === targetId) ?? -1
				index = found >= 0 ? found : (mods?.length ?? 0)
			}

			const visited = new Set<string>()
			const recStack = new Set<string>()

			if (detectCycle(sourceId, visited, recStack)) {
				throw new Error(
					`Cycle detected: adding edge from '${sourceId}' to '${targetId}' would create a cycle.`
				)
			}

			edges.push({
				id: options?.customId || `edge:${sourceId}->${targetId}`,
				source: sourceId,
				target: targetId,
				type: options?.type ?? 'edge',
				data: {
					sourceId,
					targetId,
					branch,
					eventHandlers,
					simplifiedTriggerView: simplifiableFlow?.simplifiedFlow,
					disableMoveIds: options?.disableMoveIds,
					index,
					// Only what the edge renderer reads. Anything listed here lands on every edge,
					// so a value that changes each poll invalidates the whole edge set and makes
					// Svelte re-create each one.
					disableAi: extra.disableAi,
					isOwner: extra.isOwner,
					insertable: extra.insertable && !options?.disableInsert && prefix == undefined,
					shouldOffsetInsertBtnDueToAssetNode: nodeIdsWithOutputAssets.has(sourceId),
					handler: options?.handler
				},
				selectable: false
			})
		}

		const inputAssets = extra.additionalAssetsMap?.['Input']
		const inputNode: NodeLayout = {
			id: 'Input',
			type: 'input2',
			data: {
				eventHandlers: eventHandlers,
				hasPreprocessor: !!preprocessorModule || flowPathForTriggerNode == undefined,
				insertable: extra.insertable,
				disableAi: extra.disableAi,
				cache: extra.cache,
				earlyStop: extra.earlyStop,
				editMode: extra.editMode,
				isRunning: extra.isRunning,
				individualStepTests: extra.individualStepTests,
				showJobStatus: extra.showJobStatus,
				flowHasChanged: extra.flowHasChanged,
				chatInputEnabled: extra.chatInputEnabled,
				moduleAction: extra.moduleActions?.['Input'],
				...(inputAssets ? { assets: inputAssets } : {})
			}
		}

		let triggerNode: NodeLayout | undefined = undefined
		if (flowPathForTriggerNode) {
			triggerNode = {
				id: 'Trigger',
				type: 'trigger',
				...(extra.triggerContent && { selectable: false, focusable: false }),
				data: {
					content: extra.triggerContent,
					simplifiableFlow: simplifiableFlow,
					path: flowPathForTriggerNode,
					newFlow: extra.newFlow,
					eventHandlers: eventHandlers,
					isEditor: extra.insertable,
					disableAi: extra.disableAi
				}
			}
			nodes.push(triggerNode)
			if (preprocessorModule != null && preprocessorModule != undefined) {
				addEdge('Trigger', preprocessorModule.id, undefined, undefined, {
					type: 'empty'
				})
			} else {
				addEdge('Trigger', 'Input', undefined, undefined, {
					type: 'empty'
				})
			}
		}

		const resultNode: NodeLayout = {
			id: 'Result',
			data: {
				eventHandlers: eventHandlers,
				success: success,
				editMode: extra.editMode,
				showJobStatus: extra.showJobStatus
			},
			type: 'result'
		}

		if (simplifiableFlow?.simplifiedFlow !== true) {
			nodes.push(inputNode)
			nodes.push(resultNode)
		}

		function processModules(
			items: FlowStructureNode[],
			branch: { rootId: string; branch: number } | undefined,
			beforeNode: NodeLayout,
			nextNode: NodeLayout | undefined,
			simplifiedTriggerView: boolean,
			prefix: string | undefined,
			disableMoveIds: string[] = [],
			parentIndex?: string,
			// Node an error handler's output goes to when one of these steps fails: the enclosing
			// loop or branch-all collects it as that iteration's entry, a branch-one passes it
			// through, and otherwise it is the end of the flow drawn (Result, or an expanded
			// subflow's end).
			handlerTarget?: string
		) {
			// For subflow prefix rewriting, clone modules into moduleMap with prefixed IDs
			// (avoid mutating reactive originals which would trigger state_unsafe_mutation in $derived)
			if (prefix != undefined) {
				items.forEach((item) => {
					if (item.kind === 'group') return
					const newId = 'subflow:' + prefix + item.id
					const m = moduleMap.get(newId)
					if (m) {
						const oid = m['oid'] ?? m.id
						const clone = { ...m, id: newId, oid } as FlowModule & { oid: string }
						clone['oid'] = oid
						moduleMap.set(newId, clone)
						item.id = newId
					}
				})
			}
			let previousId: string | undefined = undefined

			if (items.length === 0) {
				if (nextNode) {
					addEdge(beforeNode.id, nextNode.id, branch, prefix, {
						currentItems: items,
						disableMoveIds
					})
				}
			} else {
				items.forEach((item, index) => {
					// --- Group items ---
					if (item.kind === 'group') {
						const g = item.group!
						const gId = item.id

						if (collapsedGroupIds.has(gId)) {
							// Collapsed group: single node
							const nodeId = `collapsed-group:${gId}`
							const leafIds = collectLeafIds(item.branches[0].children)
							nodes.push({
								id: nodeId,
								data: {
									groupId: gId,
									summary: g.summary,
									note: g.note,
									color: g.color,
									autocollapse: g.autocollapse,
									stepCount: item.moduleIds?.length ?? 0,
									modules: leafIds
										.map((id) => moduleMap.get(prefix != undefined ? 'subflow:' + prefix + id : id))
										.filter((m): m is FlowModule => !!m),
									isOwner: extra.isOwner,
									showNotes,
									editMode: prefix == undefined && extra.editMode,
									eventHandlers
								},
								type: 'collapsedGroup',
								selectable: false
							})

							// Wire: previous → collapsedGroup
							if (index > 0 && previousId) {
								addEdge(previousId, nodeId, branch, prefix, {
									currentItems: items,
									disableMoveIds
								})
							}

							previousId = nodeId
						} else {
							// Expanded group: head → recurse → end
							const headId = `group:${gId}`
							const endId = `group:${gId}-end`
							const localDisableMoveIds = [...disableMoveIds, headId]

							const headNode: NodeLayout = {
								id: headId,
								data: {
									groupId: gId,
									summary: g.summary,
									note: g.note,
									color: g.color,
									autocollapse: g.autocollapse,
									editMode: prefix == undefined && extra.editMode,
									showNotes,
									eventHandlers
								},
								type: 'groupHead',
								selectable: false
							}

							const endNode: NodeLayout = {
								id: endId,
								data: {
									groupId: gId
								},
								type: 'groupEnd',
								selectable: false
							}

							nodes.push(headNode)
							nodes.push(endNode)

							// Wire: previous → headNode
							if (index > 0 && previousId) {
								addEdge(previousId, headId, branch, prefix, {
									currentItems: items,
									disableMoveIds
								})
							}

							// Recurse inner modules
							processModules(
								item.branches[0].children,
								{ rootId: headId, branch: 0 },
								headNode,
								endNode,
								simplifiedTriggerView,
								prefix,
								localDisableMoveIds,
								parentIndex,
								handlerTarget
							)

							previousId = endId
						}

						// Shared first/last edge wiring for groups
						if (index === 0) {
							addEdge(
								beforeNode.id,
								collapsedGroupIds.has(gId) ? `collapsed-group:${gId}` : `group:${gId}`,
								undefined,
								prefix,
								{
									currentItems: items,
									disableMoveIds,
									disableInsert: simplifiedTriggerView
								}
							)
						}

						if (index === items.length - 1 && previousId && nextNode) {
							addEdge(previousId, nextNode.id, branch, prefix, {
								currentItems: items,
								disableMoveIds
							})
						}

						return
					}

					// --- Regular FlowModule items ---
					const module = moduleMap.get(item.id)
					if (!module) return
					const localDisableMoveIds = [...disableMoveIds, module.id]
					if (handlerTarget) {
						handlerTargets[module.id] = handlerTarget
					}

					// Inter-module edge: connect previous → current (expanded subflows handle their own)
					if (index > 0 && previousId && expandedSubflows[module.id] == undefined) {
						addEdge(previousId, module.id, branch, prefix, {
							currentItems: items,
							disableMoveIds
						})
					}

					if (module.value.type === 'branchall') {
						// Start
						addNode(module)

						// "Collect result of each branch" node
						const endNode: NodeLayout = {
							id: `${module.id}-end`,
							data: {
								id: module.id,
								eventHandlers: eventHandlers
							},
							type: 'branchAllEnd'
						}

						nodes.push(endNode)

						if (module.value.branches.length === 0) {
							// Add a "No branches" node
							const startNode: NodeLayout = {
								id: `${module.id}-branch-0`,
								data: {
									id: module.id,
									branchIndex: -1,
									eventHandlers: eventHandlers,
									branchOne: false,
									label: 'No branches'
								},
								type: 'noBranch'
							}

							nodes.push(startNode)

							addEdge(module.id, startNode.id, { rootId: module.id, branch: 0 }, prefix, {
								type: 'empty'
							})
							addEdge(startNode.id, endNode.id, { rootId: module.id, branch: 0 }, prefix, {
								type: 'empty'
							})
						} else {
							module.value.branches.forEach((branch, branchIndex) => {
								// Start node by branch

								const startNode: NodeLayout = {
									id: `${module.id}-branch-${branchIndex}`,
									data: {
										label: defaultIfEmptyString(branch.summary, `Branch ${branchIndex + 1}`),
										id: module.id,
										branchIndex: branchIndex,
										eventHandlers: eventHandlers,
										insertable: extra.insertable,
										branchOne: false
									},
									type: 'branchAllStart'
								}

								nodes.push(startNode)

								addEdge(
									module.id,
									startNode.id,
									{ rootId: module.id, branch: branchIndex },
									prefix,
									{
										type: 'empty'
									}
								)

								processModules(
									item.branches[branchIndex]?.children ?? [],
									{ rootId: module.id, branch: branchIndex },
									startNode,
									endNode,
									false,
									prefix,
									localDisableMoveIds,
									parentIndex
										? `${parentIndex}-${index}-${branchIndex}`
										: `${index}-${branchIndex}`,
									endNode.id
								)
							})
						}

						previousId = endNode.id
					} else if (module.value.type === 'forloopflow') {
						if (!simplifiedTriggerView) {
							addNode(module, { mayRunErrorHandler: loopMayRunErrorHandler(module, prefix) })
						}

						const startNode: NodeLayout = {
							id: `${module.id}-start`,
							data: {
								id: module.id,
								module: moduleMap.get(module.id) ?? module,
								simplifiedTriggerView,
								eventHandlers: eventHandlers,
								editMode: extra.editMode,
								selectedId: extra.selectedId
							},
							type: 'forLoopStart'
						}

						if (!simplifiedTriggerView) {
							addEdge(module.id, startNode.id, undefined, prefix, {
								type: 'empty'
							})
						} else if (previousId) {
							addEdge(previousId, startNode.id, undefined, prefix, {
								type: 'empty'
							})
						}

						const endNode: NodeLayout = {
							id: `${module.id}-end`,
							data: {
								id: module.id,
								eventHandlers: eventHandlers,
								simplifiedTriggerView
							},
							type: 'forLoopEnd'
						}

						nodes.push(startNode)
						nodes.push(endNode)

						const selectedIterIndex = extra.flowModuleStates?.[module.id]?.selectedForloopIndex

						processModules(
							item.branches[0]?.children ?? [],
							{ rootId: module.id, branch: 0 },
							startNode,
							endNode,
							false,
							prefix,
							localDisableMoveIds,
							parentIndex
								? `${parentIndex}-${index}-${selectedIterIndex ?? '?'}`
								: `${index}-${selectedIterIndex ?? '?'}`,
							endNode.id
						)

						previousId = endNode.id
					} else if (module.value.type === 'whileloopflow') {
						addNode(module, { mayRunErrorHandler: loopMayRunErrorHandler(module, prefix) })

						const startNode: NodeLayout = {
							id: `${module.id}-start`,
							data: {
								eventHandlers: eventHandlers
							},
							type: 'whileLoopStart'
						}
						addEdge(module.id, startNode.id, { rootId: module.id, branch: 0 }, prefix, {
							type: 'empty'
						})

						const endNode: NodeLayout = {
							id: `${module.id}-end`,
							data: { ...extra },
							type: 'whileLoopEnd'
						}

						nodes.push(startNode)
						nodes.push(endNode)

						const selectedIterIndex = extra.flowModuleStates?.[module.id]?.selectedForloopIndex

						processModules(
							item.branches[0]?.children ?? [],
							{ rootId: module.id, branch: 0 },
							startNode,
							endNode,
							false,
							prefix,
							localDisableMoveIds,
							parentIndex
								? `${parentIndex}-${index}-${selectedIterIndex ?? '?'}`
								: `${index}-${selectedIterIndex ?? '?'}`,
							endNode.id
						)

						previousId = endNode.id
					} else if (module.value.type === 'branchone') {
						addNode(module)

						const endNode: NodeLayout = {
							id: `${module.id}-end`,
							data: {
								eventHandlers: eventHandlers,
								id: module.id
							},
							type: 'branchOneEnd'
						}
						nodes.push(endNode)
						// The handler's output is the branch-one's result, which ends the flow unless the
						// branch-one continues on error.
						const branchHandlerTarget = module.continue_on_error ? endNode.id : handlerTarget

						const defaultBranch: NodeLayout = {
							id: `${module.id}-branch-default`,
							data: {
								label: 'Default',
								id: module.id,
								branchIndex: -1,
								eventHandlers: eventHandlers,
								insertable: extra.insertable,
								preLabel: undefined,
								selected: false,
								modules: module.value.default
							},
							type: 'branchOneStart'
						}

						nodes.push(defaultBranch)

						addEdge(module.id, defaultBranch.id, { rootId: module.id, branch: 0 }, prefix, {
							type: 'empty'
						})

						processModules(
							item.branches[0]?.children ?? [],
							{ rootId: module.id, branch: 0 },
							defaultBranch,
							endNode,
							false,
							prefix,
							localDisableMoveIds,
							parentIndex ? `${parentIndex}-${index}` : index.toString(),
							branchHandlerTarget
						)

						module.value.branches.forEach((branch, branchIndex) => {
							// Start node by branch

							const startNode: NodeLayout = {
								id: `${module.id}-branch-${branchIndex}`,
								data: {
									label: defaultIfEmptyString(branch.summary, 'Branch ' + (branchIndex + 1)),
									preLabel: branch.summary ? '' : branch.expr,
									id: module.id,
									branchIndex: branchIndex,
									eventHandlers: eventHandlers,
									insertable: extra.insertable,
									selected: false,
									modules: branch.modules
								},
								type: 'branchOneStart'
							}

							nodes.push(startNode)

							addEdge(module.id, startNode.id, { rootId: module.id, branch: branchIndex }, prefix, {
								type: 'empty'
							})

							processModules(
								item.branches[branchIndex + 1]?.children ?? [],
								{ rootId: module.id, branch: branchIndex + 1 },
								startNode,
								endNode,
								false,
								prefix,
								localDisableMoveIds,
								parentIndex ? `${parentIndex}-${index}` : index.toString(),
								branchHandlerTarget
							)
						})

						previousId = endNode.id
					} else if (module.value.type === 'trycatch') {
						addNode(module)

						const endNode: NodeLayout = {
							id: `${module.id}-end`,
							data: {
								eventHandlers: eventHandlers,
								id: module.id,
								label: 'Result of try, or of catch if it ran'
							},
							type: 'branchOneEnd'
						}
						nodes.push(endNode)

						const { catch_if } = module.value
						const lanes = [
							{ label: 'Try', preLabel: undefined, suffix: 'default', modules: module.value.try },
							{ label: 'Catch', preLabel: catch_if, suffix: '0', modules: module.value.catch }
						]
						const startNodes = lanes.map(
							(lane, laneIndex): NodeLayout => ({
								id: `${module.id}-branch-${lane.suffix}`,
								data: {
									label: lane.label,
									preLabel: lane.preLabel,
									id: module.id,
									branchIndex: laneIndex - 1,
									eventHandlers: eventHandlers,
									// Neither lane can be deleted.
									insertable: false,
									selected: false,
									modules: lane.modules,
									isTry: laneIndex === 0
								},
								type: 'branchOneStart'
							})
						)
						nodes.push(...startNodes)
						addEdge(module.id, startNodes[0].id, { rootId: module.id, branch: 0 }, prefix, {
							type: 'empty'
						})

						// `catch` hangs off the end of `try`, not off the step: that is what makes the
						// layout put it below rather than beside.
						startNodes.forEach((startNode, laneIndex) => {
							processModules(
								item.branches[laneIndex]?.children ?? [],
								{ rootId: module.id, branch: laneIndex },
								startNode,
								startNodes[laneIndex + 1] ?? endNode,
								false,
								prefix,
								localDisableMoveIds,
								parentIndex ? `${parentIndex}-${index}` : index.toString(),
								endNode.id
							)
						})
						for (const edge of edges) {
							if (edge.target === startNodes[1].id) edge.data = { ...edge.data, intoCatch: true }
						}

						previousId = endNode.id
					} else {
						const expandedData = expandedSubflows[module.id]
						if (expandedData) {
							const expandedMods = $state.snapshot(expandedData.modules) as FlowModule[]
							const startId = `${module.id}`
							const idWithoutPrefix = module.id.startsWith('subflow:')
								? module.id.substring(8)
								: module.id
							const startNode: NodeLayout = {
								id: startId,
								data: {
									label: `Start of subflow ${idWithoutPrefix}`,
									id: startId,
									subflowId: module.id,
									eventHandlers: eventHandlers,
									preLabel: '',
									selected: false
								},
								type: 'subflowBound'
							}

							nodes.push(startNode)

							if (previousId) {
								addEdge(previousId, startNode.id, branch, prefix, {
									currentItems: items,
									disableMoveIds
								})
							} else {
								addEdge(beforeNode.id, startNode.id, undefined, prefix, {
									currentItems: items,
									disableMoveIds
								})
							}

							const endId = `${module.id}-subflow-end`
							const endNode: NodeLayout = {
								id: endId,
								data: {
									label: `End of subflow ${idWithoutPrefix}`,
									id: endId,
									subflowId: module.id,
									eventHandlers: eventHandlers,
									preLabel: '',
									selected: false
								},
								type: 'subflowBound'
							}

							nodes.push(endNode)

							const subflowPrefix = buildPrefix(prefix, module['oid'] ?? module.id)
							// Under their prefixed ids: a raw id would shadow a step of the drawing
							// flow, or of another expansion, that shares it.
							for (const em of getAllModules(expandedMods)) {
								moduleMap.set('subflow:' + subflowPrefix + em.id, em)
							}

							const expandedGroups = (expandedData.groups ?? []).map((g) => ({
								...g,
								id: groupKey(expandedSubflowGroup(module.id, g)),
								moduleIds: computeGroupModuleIds(g.start_id, g.end_id, getAllModules(expandedMods))
							}))

							if (expandedData.failureModule) {
								failureModulesByPrefix['subflow:' + subflowPrefix] = expandedData.failureModule
							}
							processModules(
								buildStructureTree(expandedMods, expandedGroups),
								undefined,
								startNode,
								endNode,
								false,
								subflowPrefix,
								localDisableMoveIds,
								undefined,
								endId
							)

							previousId = endNode.id
						} else {
							addNode(module)
							previousId = module.id
						}
					}

					if (index === 0 && expandedSubflows[module.id] == undefined) {
						addEdge(beforeNode.id, module.id, undefined, prefix, {
							currentItems: items,
							disableMoveIds,
							disableInsert: simplifiedTriggerView
						})
					}

					if (index === items.length - 1 && previousId && nextNode) {
						addEdge(previousId, nextNode.id, branch, prefix, {
							currentItems: items,
							disableMoveIds
						})
					}
				})
			}
		}

		const topLevelItems = structureTree

		if (simplifiableFlow?.simplifiedFlow === true && triggerNode) {
			processModules(topLevelItems, undefined, triggerNode, undefined, true, undefined)
		} else {
			processModules(
				topLevelItems,
				undefined,
				inputNode,
				resultNode,
				false,
				undefined,
				[],
				undefined,
				resultNode.id
			)
		}

		// Before the failure markers: the preprocessor can be the step that failed, and a marker is
		// only anchored to a step already present in `nodes`.
		if (preprocessorModule) {
			addNode(preprocessorModule)
			const id = JSON.parse(JSON.stringify(preprocessorModule.id))
			addEdge(id, 'Input', undefined, undefined, { type: 'empty' })
		}

		// Keyed by failing step, so a step that failed several times (loop iterations each run
		// their own handler, with ids like `failure-0-1`) gets one marker, not a stack of them.
		let toAdd: Record<string, { id: string; module: FlowModule }> = {}
		Object.keys(extra.flowModuleStates ?? {}).forEach((id) => {
			for (const [nodePrefix, module] of Object.entries(failureModulesByPrefix)) {
				// Exact, so a nested subflow step whose id starts with `failure` is not taken for
				// its parent's handler.
				if (!id.startsWith(nodePrefix) || !/^failure[^:]*$/.test(id.slice(nodePrefix.length)))
					continue
				const failureState = extra.flowModuleStates?.[id] as GraphModuleState | undefined
				if (failureState?.parent_module) {
					toAdd[nodePrefix + failureState.parent_module] = { id, module }
				}
			}
		})

		Object.entries(toAdd).forEach(([parentId, { id, module }]) => {
			// Run state outlives the flow it ran on: a step deleted since the run keeps its marker
			// in `flowModuleStates`. Anchoring the marker to a step that is no longer in the graph
			// leaves a parent id no node answers to, which the layout cannot sort.
			if (!nodes.some((n) => n.id === parentId)) {
				return
			}
			addFailureNode({ ...module, id })
			// An expanded subflow step failed as a whole, so its marker hangs off the subflow's end.
			const anchor = expandedSubflows[parentId] ? `${parentId}-subflow-end` : parentId
			addEdge(anchor, id, undefined, undefined, { type: 'empty', handler: true })
			const target = handlerTargets[parentId]
			// The failure went to the handler, so the step's own way out was not taken, even where
			// it leads to a node with no run state of its own (a loop or branch end). A loop or
			// branch that failed as a whole leaves through its end node. Where the way out leads to
			// the handler's own target, the handler's edge replaces it: drawn both, they read as
			// two paths into that node.
			const exits = [anchor, `${anchor}-end`]
			for (const edge of edges) {
				if (exits.includes(edge.source) && edge.target !== id) {
					edge.data = { ...edge.data, bypassed: edge.target === target ? 'replaced' : true }
				}
			}
			// The step's own edge stays: the steps after it are still part of the flow, and their
			// state shows they did not run. Kept out of `parents`, which the layout reads: an edge
			// leaving a branch for Result would pull Result into that branch's group.
			if (target) {
				edges.push({
					id: `edge:${id}->${target}`,
					source: id,
					target,
					type: 'empty',
					data: { handler: true },
					selectable: false
				})
			}
		})

		if (failureModule && !extra.flowModuleStates) {
			addFailureNode(failureModule)
		}

		Object.keys(parents).forEach((key) => {
			const node = nodes.find((n) => n.id === key)

			if (node) {
				node.parentIds = parents[key]
			}
		})

		if (useDataflow && selectedId) {
			let deps = getDependeeAndDependentComponents(selectedId, modules ?? [], failureModule)

			if (deps) {
				Object.entries(deps.dependees).forEach((x, i) => {
					const inputs = x[1]

					inputs?.forEach((input, index) => {
						let pid = x[0]

						if (input?.startsWith('flow_input.iter')) {
							const parent = dfsByModule(selectedId, modules ?? [])?.pop()

							if (parent?.id) {
								pid = parent.id
							}
						}

						addEdge(pid, selectedId, undefined, undefined, {
							customId: `dep-${pid}-${selectedId}-${input}-${index}`,
							type: 'dataflowedge'
						})
					})
				})

				Object.entries(deps.dependents).forEach((x, i) => {
					let pid = x[0]

					addEdge(selectedId, pid, undefined, undefined, {
						customId: `dep-${selectedId}-${pid}-${i}`,
						type: 'dataflowedge'
					})
				})
			}
		}

		// Static, so it never invalidates the edge set; the renderer reads run state on its own.
		const stepIds = new Set(nodes.filter((n) => n.type === 'module').map((n) => n.id))
		for (const edge of edges) {
			if (edge.type !== 'edge' && edge.type !== 'empty') continue
			const steps = [edge.source, edge.target].filter((id) => stepIds.has(id))
			if (steps.length) edge.data = { ...edge.data, steps }
		}

		return { nodes: Object.fromEntries(nodes.map((n) => [n.id, n])), edges }
	} catch (e) {
		return {
			nodes: {},
			edges: [],
			error: e
		}
	}
}
