import { sugiyama, dagStratify, coordCenter, decrossTwoLayer, decrossOpt } from 'd3-dag'
import { NODE } from './util'
import { GROUP_HEADER_HEIGHT } from './groupEditor.svelte'

type LayoutNode = {
	id: string
	parentIds?: string[]
	// Start bound of an expanded subflow, whose end bound is `${id}${SUBFLOW_END_SUFFIX}`.
	// Set by the caller: step ids may themselves end in `-subflow-end`.
	subflowHead?: boolean
}

type LayoutConstants = {
	nodeWidth: number
	nodeHeight: number
	gapH: number
	gapV: number
}

type CompoundGroup = {
	type: 'branch' | 'stacked' | 'loop' | 'group' | 'subflow'
	headId: string
	endId: string
	branches: {
		labelId: string
		innerIds: string[]
	}[]
}

type LayoutResult = {
	positions: Map<string, { x: number; y: number }>
	bbox: { width: number; height: number }
	contentMinX: number
	groupDimensions?: Map<string, { width: number; height: number }>
}

const LOOP_INDENT = 25
const STACKED_INDENT = 40
export const GROUP_PADDING = 16
export const GROUP_TOP_PADDING = 32
export const SUBFLOW_END_SUFFIX = '-subflow-end'

/**
 * Detect compound groups from a flat list of node IDs.
 * Uses ID naming conventions from graphBuilder:
 * - BranchAll/BranchOne: node X has children X-branch-N and X-end
 * - Try/catch: same ids, but each branch label after the first follows the branch before it
 * - ForLoop/WhileLoop: node X has child X-start and X-end
 * - Expanded subflow: start bound X (flagged subflowHead by the caller) and end bound X-subflow-end
 */
function detectGroups(
	nodeIds: Set<string>,
	allNodes: Map<string, LayoutNode>,
	childrenMap: Map<string, string[]>
): CompoundGroup[] {
	const groups: CompoundGroup[] = []

	for (const id of nodeIds) {
		if (allNodes.get(id)?.subflowHead) {
			const endId = id + SUBFLOW_END_SUFFIX
			if (!nodeIds.has(endId)) continue
			const innerIds = findInnerIds(id, endId, nodeIds, childrenMap)
			if (innerIds.length > 0) {
				groups.push({
					type: 'subflow',
					headId: id,
					endId,
					branches: [{ labelId: innerIds[0], innerIds: innerIds.slice(1) }]
				})
			}
			continue
		}
		if (!id.endsWith('-end')) continue

		// Extract base ID (everything before -end)
		const baseId = id.slice(0, -4)
		if (!nodeIds.has(baseId)) continue

		const baseNode = allNodes.get(baseId)
		if (!baseNode) continue

		// Check for branch pattern: probe for baseId-branch-N nodes directly
		const branchLabelIds: string[] = []
		if (nodeIds.has(`${baseId}-branch-default`)) {
			branchLabelIds.push(`${baseId}-branch-default`)
		}
		for (let i = 0; nodeIds.has(`${baseId}-branch-${i}`); i++) {
			branchLabelIds.push(`${baseId}-branch-${i}`)
		}

		// Check for loop pattern: baseId-start node
		const hasStart = nodeIds.has(`${baseId}-start`)

		if (branchLabelIds.length > 0) {
			const stacked = branchLabelIds
				.slice(1)
				.some((labelId) => !allNodes.get(labelId)?.parentIds?.includes(baseId))
			// Branches are already in correct order: default first, then 0, 1, 2...
			const branches = branchLabelIds.map((labelId, i) => ({
				labelId,
				innerIds: findInnerIds(
					labelId,
					stacked ? (branchLabelIds[i + 1] ?? id) : id,
					nodeIds,
					childrenMap
				)
			}))

			groups.push({ type: stacked ? 'stacked' : 'branch', headId: baseId, endId: id, branches })
		} else if (hasStart) {
			const innerIds = findInnerIds(`${baseId}-start`, id, nodeIds, childrenMap)

			groups.push({
				type: 'loop',
				headId: baseId,
				endId: id,
				branches: [{ labelId: `${baseId}-start`, innerIds }]
			})
		} else if (baseId.startsWith('group:')) {
			// Group pattern: group:{groupId} head + group:{groupId}-end
			// Body is everything reachable from head to end
			const innerIds = findInnerIds(baseId, id, nodeIds, childrenMap)
			if (innerIds.length > 0) {
				groups.push({
					type: 'group',
					headId: baseId,
					endId: id,
					branches: [{ labelId: innerIds[0], innerIds: innerIds.slice(1) }]
				})
			}
		}
	}

	return groups
}

/**
 * Find inner node IDs between a label/start node and an end node.
 * These are nodes that are reachable from the label node but not including
 * the label or end node themselves.
 */
function findInnerIds(
	labelId: string,
	endId: string,
	nodeIds: Set<string>,
	childrenMap: Map<string, string[]>
): string[] {
	const inner: string[] = []
	const visited = new Set<string>()

	// BFS from label to find all reachable nodes before end
	const queue = [labelId]
	visited.add(labelId)
	visited.add(endId) // Don't traverse past end

	let qi = 0
	while (qi < queue.length) {
		const current = queue[qi++]
		const kids = childrenMap.get(current) ?? []
		for (const kid of kids) {
			if (visited.has(kid)) continue
			if (!nodeIds.has(kid)) continue
			visited.add(kid)
			inner.push(kid)
			queue.push(kid)
		}
	}

	return inner
}

/**
 * Run sugiyama layout on a set of nodes with parent relationships.
 * Returns x,y positions for each node, centered at x=0.
 */
function runSugiyama(
	nodes: { id: string; parentIds?: string[] }[],
	constants: LayoutConstants,
	nodeSizes?: Map<string, { width: number; height: number }>
): { positions: Map<string, { x: number; y: number }>; width: number; height: number } {
	if (nodes.length === 0) {
		return { positions: new Map(), width: 0, height: 0 }
	}

	if (nodes.length === 1) {
		const pos = new Map<string, { x: number; y: number }>()
		pos.set(nodes[0].id, { x: 0, y: 0 })
		const w = nodeSizes?.get(nodes[0].id)?.width ?? constants.nodeWidth
		const h = nodeSizes?.get(nodes[0].id)?.height ?? constants.nodeHeight
		return { positions: pos, width: w, height: h }
	}

	const nodeIdSet = new Set(nodes.map((n) => n.id))
	const dagNodes = nodes.map((n) => ({
		id: n.id,
		parentIds: (n.parentIds ?? []).filter((pid) => nodeIdSet.has(pid))
	}))

	const dag = dagStratify().id(({ id }: { id: string }) => id)(dagNodes)

	let boxSize: { width: number; height: number }
	try {
		const layout = sugiyama()
			.decross(nodes.length > 20 ? decrossTwoLayer() : decrossOpt())
			.coord(coordCenter())
			.nodeSize((d: any) => {
				const nodeId = d?.data?.id ?? ''
				const size = nodeSizes?.get(nodeId)
				const w = size?.width ?? constants.nodeWidth
				const h = size?.height ?? constants.nodeHeight
				return [w + constants.gapH, h + constants.gapV] as readonly [number, number]
			})
		boxSize = layout(dag as any) as any
	} catch (e) {
		console.debug('[compoundLayout] decrossOpt failed, falling back to decrossTwoLayer:', e)
		const layout = sugiyama()
			.decross(decrossTwoLayer())
			.coord(coordCenter())
			.nodeSize((d: any) => {
				const nodeId = d?.data?.id ?? ''
				const size = nodeSizes?.get(nodeId)
				const h = size?.height ?? constants.nodeHeight
				return [constants.nodeWidth + constants.gapH, h + constants.gapV]
			})
		boxSize = layout(dag as any) as any
	}

	const positions = new Map<string, { x: number; y: number }>()
	for (const desc of dag.descendants()) {
		const nodeId = desc.data.id
		// sugiyama returns CENTER positions; convert to TOP by subtracting half the node's allocated height
		const h = nodeSizes?.get(nodeId)?.height ?? constants.nodeHeight
		const rawY = (desc as any).y ?? 0
		positions.set(nodeId, {
			x: (desc as any).x ?? 0,
			y: rawY - (h + constants.gapV) / 2
		})
	}

	// Normalize y so minimum = 0
	let minY = Infinity
	for (const pos of positions.values()) {
		minY = Math.min(minY, pos.y)
	}
	if (minY !== Infinity && minY !== 0) {
		for (const pos of positions.values()) {
			pos.y -= minY
		}
	}

	// Normalize x so center of bbox = 0 (important for nested branch placement)
	let minX = Infinity
	let maxX = -Infinity
	for (const pos of positions.values()) {
		minX = Math.min(minX, pos.x)
		maxX = Math.max(maxX, pos.x)
	}
	if (minX !== Infinity) {
		const centerX = (minX + maxX) / 2
		for (const pos of positions.values()) {
			pos.x -= centerX
		}
	}

	return { positions, width: boxSize.width, height: boxSize.height }
}

/**
 * Recursive compound layout.
 *
 * 1. Detect compound groups at this level
 * 2. For each group, recursively lay out each branch
 * 3. Compute wrapper bbox for each group
 * 4. Replace group nodes with a single wrapper pseudo-node
 * 5. Run sugiyama on the simplified graph
 * 6. Expand wrapper positions back to absolute positions
 */
/**
 * Build nodeSizes map for sugiyama from nodeExtraSpace.
 * Each node's effective height = top + NODE.height + bottom.
 */
function buildNodeSizes(
	nodeIds: string[],
	constants: LayoutConstants,
	nodeExtraSpace?: Map<string, { top: number; bottom: number; left: number; right: number }>
): Map<string, { width: number; height: number }> | undefined {
	if (!nodeExtraSpace || nodeExtraSpace.size === 0) return undefined
	const sizes = new Map<string, { width: number; height: number }>()
	for (const id of nodeIds) {
		const extra = nodeExtraSpace.get(id)
		if (extra && (extra.top > 0 || extra.bottom > 0 || extra.left > 0 || extra.right > 0)) {
			sizes.set(id, {
				width: constants.nodeWidth + extra.left + extra.right,
				height: constants.nodeHeight + extra.top + extra.bottom
			})
		}
	}
	return sizes.size > 0 ? sizes : undefined
}

const MAX_RECURSION_DEPTH = 50

function layoutLevel(
	nodeIds: string[],
	allNodes: Map<string, LayoutNode>,
	constants: LayoutConstants,
	childrenMap: Map<string, string[]>,
	depth: number = 0,
	nodeExtraSpace?: Map<string, { top: number; bottom: number; left: number; right: number }>
): LayoutResult {
	const positions = new Map<string, { x: number; y: number }>()
	const nodeIdSet = new Set(nodeIds)

	if (nodeIds.length === 0) {
		return {
			positions,
			bbox: { width: constants.nodeWidth, height: 0 },
			contentMinX: 0
		}
	}

	if (depth >= MAX_RECURSION_DEPTH) {
		console.warn('[compoundLayout] Max recursion depth reached, falling back to flat layout')
		const flatNodes = nodeIds.map((id) => {
			const n = allNodes.get(id)!
			return { id, parentIds: (n.parentIds ?? []).filter((pid) => nodeIdSet.has(pid)) }
		})
		const extraSizes = buildNodeSizes(
			flatNodes.map((n) => n.id),
			constants,
			nodeExtraSpace
		)
		const result = runSugiyama(flatNodes, constants, extraSizes)
		for (const [id, pos] of result.positions) {
			const extra = nodeExtraSpace?.get(id)
			if (extra) pos.y += extra.top
			positions.set(id, pos)
		}
		return { positions, bbox: { width: result.width, height: result.height }, contentMinX: 0 }
	}

	// Step 1: detect compound groups at this level
	const groups = detectGroups(nodeIdSet, allNodes, childrenMap)

	// First pass: quick set of ALL group-owned inner IDs (just for filtering nested heads)
	const allGroupOwnedIds = new Set<string>()
	for (const group of groups) {
		if (!nodeIdSet.has(group.headId)) continue
		for (const branch of group.branches) {
			// A group or subflow body starts at its first step, which can head a nested one
			allGroupOwnedIds.add(branch.labelId)
			for (const innerId of branch.innerIds) {
				allGroupOwnedIds.add(innerId)
			}
		}
	}

	// Filter to top-level groups (head not owned by another group)
	const topLevelGroups = groups.filter(
		(g) => nodeIdSet.has(g.headId) && !allGroupOwnedIds.has(g.headId)
	)

	// The head is shifted down by its reserved decoration space (group notes, assets),
	// so the body has to start below that too
	const headRow = (headId: string) => {
		const extra = nodeExtraSpace?.get(headId)
		return (extra?.top ?? 0) + constants.nodeHeight + (extra?.bottom ?? 0) + constants.gapV
	}

	// An empty branch takes no row
	const stackedBodyRow = (height: number) => (height > 0 ? height + constants.gapV : 0)

	// Build final groupOwnedIds and groupByHeadId from top-level only
	const groupOwnedIds = new Set<string>()
	const groupByHeadId = new Map<string, CompoundGroup>()
	for (const group of topLevelGroups) {
		groupByHeadId.set(group.headId, group)
		groupOwnedIds.add(group.endId)
		for (const branch of group.branches) {
			groupOwnedIds.add(branch.labelId)
			for (const innerId of branch.innerIds) {
				groupOwnedIds.add(innerId)
			}
		}
	}

	// Step 2-3: Recursively lay out each group and compute wrapper sizes
	type GroupLayout = {
		group: CompoundGroup
		branchLayouts: {
			labelId: string
			result: LayoutResult
			bbox: { width: number; height: number }
		}[]
		branchWidths: number[]
		totalWidth: number
		wrapperWidth: number
		wrapperHeight: number
		maxBranchHeight: number
	}

	const groupLayouts = new Map<string, GroupLayout>()
	const wrapperSizes = new Map<string, { width: number; height: number }>()

	for (const group of topLevelGroups) {
		const branchLayouts: GroupLayout['branchLayouts'] = []
		const isBranch = group.type === 'branch'

		for (const branch of group.branches) {
			const branchNodeIds =
				group.type === 'stacked' ? branch.innerIds : [branch.labelId, ...branch.innerIds]

			// Find sub-groups within this branch
			const result = layoutLevel(
				branchNodeIds,
				allNodes,
				constants,
				childrenMap,
				depth + 1,
				nodeExtraSpace
			)

			branchLayouts.push({
				labelId: branch.labelId,
				result,
				bbox: result.bbox
			})
		}

		// Compute wrapper dimensions
		let wrapperWidth: number
		let wrapperHeight: number
		let branchWidths: number[] = []
		let totalWidth = 0
		let maxBranchHeight = 0
		const rowHeight = constants.nodeHeight + constants.gapV

		if (isBranch) {
			// Place branches side by side horizontally
			branchWidths = branchLayouts.map((bl) => Math.max(bl.bbox.width, constants.nodeWidth))
			const gaps = Math.max(0, branchWidths.length - 1) * constants.gapH
			totalWidth = branchWidths.reduce((s, w) => s + w, 0) + gaps
			wrapperWidth = Math.max(totalWidth, constants.nodeWidth)

			maxBranchHeight = Math.max(0, ...branchLayouts.map((bl) => bl.bbox.height))
			// head row + branch content + end row
			wrapperHeight = rowHeight + maxBranchHeight + rowHeight
		} else if (group.type === 'stacked') {
			// Every label sits under the head, with its own steps indented below it
			const bodyWidth = Math.max(...branchLayouts.map((bl) => bl.bbox.width))
			wrapperWidth = Math.max(bodyWidth, constants.nodeWidth) + STACKED_INDENT * 2
			// head row + label row and body of each branch + end row
			wrapperHeight = branchLayouts.reduce(
				(h, bl) => h + rowHeight + stackedBodyRow(bl.bbox.height),
				headRow(group.headId) + constants.nodeHeight
			)
		} else if (group.type === 'group') {
			// Group: body is centered with padding on all sides
			const bodyWidth = branchLayouts[0]?.bbox.width ?? constants.nodeWidth
			const bodyHeight = branchLayouts[0]?.bbox.height ?? 0
			wrapperWidth = Math.max(bodyWidth + GROUP_PADDING * 2, constants.nodeWidth)
			maxBranchHeight = bodyHeight
			const headExtra = nodeExtraSpace?.get(group.headId)
			const groupHeadRow = GROUP_HEADER_HEIGHT + (headExtra?.bottom ?? 0) + GROUP_TOP_PADDING
			// head row + body + bottom padding
			wrapperHeight = groupHeadRow + bodyHeight + GROUP_PADDING
		} else if (group.type === 'subflow') {
			// Subflow: body centered under the head, padded like a group
			const bodyWidth = branchLayouts[0]?.bbox.width ?? constants.nodeWidth
			const bodyHeight = branchLayouts[0]?.bbox.height ?? 0
			wrapperWidth = Math.max(bodyWidth + GROUP_PADDING * 2, constants.nodeWidth)
			maxBranchHeight = bodyHeight
			// head row (with its decorations) + body + end row
			wrapperHeight = headRow(group.headId) + bodyHeight + rowHeight
		} else {
			// Loop: body is indented
			const bodyWidth = branchLayouts[0]?.bbox.width ?? constants.nodeWidth
			const bodyHeight = branchLayouts[0]?.bbox.height ?? 0
			wrapperWidth = Math.max(bodyWidth + LOOP_INDENT * 2, constants.nodeWidth)
			// head row + start row + body + end row
			wrapperHeight = rowHeight + bodyHeight + rowHeight
		}
		groupLayouts.set(group.headId, {
			group,
			branchLayouts,
			branchWidths,
			totalWidth,
			wrapperWidth,
			wrapperHeight,
			maxBranchHeight
		})
		wrapperSizes.set(group.headId, { width: wrapperWidth, height: wrapperHeight })
	}

	// Step 4: Build flattened node list for sugiyama
	// Merge into a single pass: create flatNode and compute final parentIds with end→head redirection
	const endToHead = new Map<string, string>()
	for (const group of topLevelGroups) {
		endToHead.set(group.endId, group.headId)
	}

	const flatNodes: { id: string; parentIds?: string[] }[] = []
	for (const nid of nodeIds) {
		if (groupOwnedIds.has(nid)) continue

		const originalNode = allNodes.get(nid)!
		const seen = new Set<string>()
		const newParents: string[] = []
		for (const pid of originalNode.parentIds ?? []) {
			if (!nodeIdSet.has(pid)) continue
			const resolved = endToHead.get(pid) ?? (groupOwnedIds.has(pid) ? undefined : pid)
			if (resolved && !seen.has(resolved)) {
				seen.add(resolved)
				newParents.push(resolved)
			}
		}
		flatNodes.push({ id: nid, parentIds: newParents })
	}

	// Step 5: Run sugiyama on flattened nodes
	// Merge wrapperSizes with nodeExtraSpace-derived sizes for non-group nodes
	const extraSizes = buildNodeSizes(
		flatNodes.map((n) => n.id),
		constants,
		nodeExtraSpace
	)
	const mergedSizes = new Map<string, { width: number; height: number }>()
	if (extraSizes) {
		for (const [id, size] of extraSizes) mergedSizes.set(id, size)
	}
	for (const [id, size] of wrapperSizes) mergedSizes.set(id, size)
	const sugResult = runSugiyama(
		flatNodes,
		constants,
		mergedSizes.size > 0 ? mergedSizes : undefined
	)

	// Step 6: Resolve absolute positions
	// First, set positions for regular (non-group) nodes
	// Apply per-node y-offset from nodeExtraSpace so decorations above have room
	for (const [nid, pos] of sugResult.positions) {
		if (groupByHeadId.has(nid)) continue // Handle groups separately
		const extra = nodeExtraSpace?.get(nid)
		positions.set(nid, { x: pos.x, y: pos.y + (extra?.top ?? 0) })
	}

	// Now expand group wrappers into absolute positions
	for (const [headId, gl] of groupLayouts) {
		const wrapperPos = sugResult.positions.get(headId)
		if (!wrapperPos) continue

		const rowHeight = constants.nodeHeight + constants.gapV
		const isBranch = gl.group.type === 'branch'
		const isGroup = gl.group.type === 'group'
		const isSubflow = gl.group.type === 'subflow'

		// Position the head node at the top-center of the wrapper
		// Apply extra top padding so decorations above the head node have room
		const headExtra = nodeExtraSpace?.get(headId)
		positions.set(headId, {
			x: wrapperPos.x,
			y: wrapperPos.y + (headExtra?.top ?? 0)
		})

		if (isBranch) {
			// Reuse cached branchWidths and totalWidth
			let currentX = wrapperPos.x - gl.totalWidth / 2

			for (let bi = 0; bi < gl.branchLayouts.length; bi++) {
				const bl = gl.branchLayouts[bi]
				const bw = gl.branchWidths[bi]
				const branchCenterX = currentX + bw / 2

				// Offset all branch positions relative to the branch center
				for (const [innerNodeId, innerPos] of bl.result.positions) {
					positions.set(innerNodeId, {
						x: branchCenterX + innerPos.x,
						y: wrapperPos.y + rowHeight + innerPos.y
					})
				}

				currentX += bw + constants.gapH
			}

			// Position end node below all branches
			const maxBranchHeight = gl.maxBranchHeight
			positions.set(gl.group.endId, {
				x: wrapperPos.x,
				y: wrapperPos.y + rowHeight + maxBranchHeight + constants.gapV
			})
		} else if (gl.group.type === 'stacked') {
			let y = wrapperPos.y + headRow(headId)
			for (const bl of gl.branchLayouts) {
				positions.set(bl.labelId, { x: wrapperPos.x, y })
				y += rowHeight
				for (const [innerNodeId, innerPos] of bl.result.positions) {
					positions.set(innerNodeId, {
						x: wrapperPos.x + STACKED_INDENT + innerPos.x,
						y: y + innerPos.y
					})
				}
				y += stackedBodyRow(bl.bbox.height)
			}
			positions.set(gl.group.endId, { x: wrapperPos.x, y })
		} else if (isGroup) {
			// Group: body is centered within wrapper (no x offset)
			const headExtra = nodeExtraSpace?.get(gl.group.headId)
			const groupHeadRow = GROUP_HEADER_HEIGHT + (headExtra?.bottom ?? 0) + GROUP_TOP_PADDING
			const bl = gl.branchLayouts[0]
			if (bl) {
				for (const [innerNodeId, innerPos] of bl.result.positions) {
					positions.set(innerNodeId, {
						x: wrapperPos.x + innerPos.x,
						y: wrapperPos.y + groupHeadRow + innerPos.y
					})
				}
			}

			// Position end node below body
			const bodyHeight = bl?.bbox.height ?? 0
			positions.set(gl.group.endId, {
				x: wrapperPos.x,
				y: wrapperPos.y + groupHeadRow + bodyHeight + GROUP_PADDING
			})
		} else if (isSubflow) {
			const bodyY = wrapperPos.y + headRow(headId)
			const bl = gl.branchLayouts[0]
			if (bl) {
				for (const [innerNodeId, innerPos] of bl.result.positions) {
					positions.set(innerNodeId, {
						x: wrapperPos.x + innerPos.x,
						y: bodyY + innerPos.y
					})
				}
			}
			const bodyHeight = bl?.bbox.height ?? 0
			positions.set(gl.group.endId, {
				x: wrapperPos.x,
				y: bodyY + bodyHeight + constants.gapV
			})
		} else {
			// Loop: position start, body, and end
			const bl = gl.branchLayouts[0]
			if (bl) {
				// Position body nodes with indent
				for (const [innerNodeId, innerPos] of bl.result.positions) {
					positions.set(innerNodeId, {
						x: wrapperPos.x + LOOP_INDENT + innerPos.x,
						y: wrapperPos.y + rowHeight + innerPos.y
					})
				}
			}

			// Position end node below body
			const bodyHeight = bl?.bbox.height ?? 0
			positions.set(gl.group.endId, {
				x: wrapperPos.x,
				y: wrapperPos.y + rowHeight + bodyHeight + constants.gapV
			})
		}
	}

	// Collect group dimensions from this level and child layouts
	const groupDimensions = new Map<string, { width: number; height: number }>()
	for (const [headId, gl] of groupLayouts) {
		groupDimensions.set(headId, { width: gl.wrapperWidth, height: gl.wrapperHeight })
		// Propagate child groupDimensions from recursive branch layouts
		for (const bl of gl.branchLayouts) {
			if (bl.result.groupDimensions) {
				for (const [childId, dims] of bl.result.groupDimensions) {
					groupDimensions.set(childId, dims)
				}
			}
		}
	}

	// Compute overall bbox (nodes + group wrapper extents)
	let minX = Infinity
	let maxX = -Infinity
	let minY = Infinity
	let maxY = -Infinity
	for (const [nid, pos] of positions) {
		// Group end nodes are zero-height markers — skip them
		if (nid.startsWith('group:') && nid.endsWith('-end')) continue
		const extra = nodeExtraSpace?.get(nid)
		minX = Math.min(minX, pos.x - constants.nodeWidth / 2 - (extra?.left ?? 0))
		maxX = Math.max(maxX, pos.x + constants.nodeWidth / 2 + (extra?.right ?? 0))
		// Account for top decoration space above the node
		minY = Math.min(minY, pos.y - (extra?.top ?? 0))
		maxY = Math.max(maxY, pos.y + constants.nodeHeight + (extra?.bottom ?? 0))
	}
	// Account for group wrapper extents in bbox (e.g. LOOP_INDENT makes wrappers wider than nodes)
	for (const [headId, gl] of groupLayouts) {
		const pos = sugResult.positions.get(headId)
		if (!pos) continue
		minX = Math.min(minX, pos.x - gl.wrapperWidth / 2)
		maxX = Math.max(maxX, pos.x + gl.wrapperWidth / 2)
		maxY = Math.max(maxY, pos.y + gl.wrapperHeight)
	}

	const contentMinX = minX === Infinity ? 0 : minX

	const bboxWidth = maxX - minX
	const bboxHeight = maxY - (positions.size > 0 ? minY : 0)

	const finalBbox = {
		width: Math.max(bboxWidth, constants.nodeWidth),
		height: Math.max(bboxHeight, 0)
	}
	return {
		positions,
		bbox: finalBbox,
		contentMinX,
		groupDimensions: groupDimensions.size > 0 ? groupDimensions : undefined
	}
}

/**
 * Main entry point for compound layout.
 *
 * Takes the flat list of nodes and edges from graphBuilder and produces
 * absolute positions that account for compound structure (branches, loops).
 *
 * nodeExtraSpace: per-node top/bottom/left/right padding that should be allocated in layout.
 * After layout, each node's y is shifted down by its top padding so decorations
 * (assets, AI tools, group headers) have room above. Left/right padding widens the
 * column allocated to the node so neighbors are pushed further away.
 */
export function compoundLayout(
	nodes: LayoutNode[],
	constants?: Partial<LayoutConstants>,
	nodeExtraSpace?: Map<string, { top: number; bottom: number; left: number; right: number }>
): LayoutResult {
	const c: LayoutConstants = {
		nodeWidth: constants?.nodeWidth ?? NODE.width,
		nodeHeight: constants?.nodeHeight ?? NODE.height,
		gapH: constants?.gapH ?? NODE.gap.horizontal,
		gapV: constants?.gapV ?? NODE.gap.vertical
	}

	// Build node map
	const allNodes = new Map<string, LayoutNode>()
	for (const n of nodes) {
		allNodes.set(n.id, n)
	}

	// Build children map once (reverse of parentIds), shared across all recursion levels
	const childrenMap = new Map<string, string[]>()
	for (const [nid, node] of allNodes) {
		for (const pid of node.parentIds ?? []) {
			if (!childrenMap.has(pid)) childrenMap.set(pid, [])
			childrenMap.get(pid)!.push(nid)
		}
	}

	const nodeIds = nodes.map((n) => n.id)
	const result = layoutLevel(nodeIds, allNodes, c, childrenMap, 0, nodeExtraSpace)

	// Shift positions so minX=0 (left-aligned).
	// FlowGraphV2 centers with: xCenter = viewport/2 - bbox.width/2
	// which assumes positions start at x=0.
	if (result.positions.size > 0) {
		const minX = result.contentMinX
		if (minX !== 0 && minX !== Infinity) {
			for (const pos of result.positions.values()) {
				pos.x -= minX
			}
		}
	}

	// Check for missing nodes
	const missing = nodes.filter((n) => !result.positions.has(n.id))
	if (missing.length > 0) {
		console.warn(
			'[compoundLayout] MISSING positions for:',
			missing.map((n) => n.id)
		)
	}

	return result
}
