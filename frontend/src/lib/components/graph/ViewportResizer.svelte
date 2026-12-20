<script lang="ts">
	import { useSvelteFlow } from '@xyflow/svelte'
	import { untrack } from 'svelte'
	import { NODE } from './util'

	let { width, nodes, height, frameTop = 0 } = $props()
	const { setViewport, getViewport } = useSvelteFlow()

	const bounds = $derived.by(() => {
		let extent = 0
		let bottom = 0
		if (frameTop) {
			for (const node of nodes) {
				if (node.type === 'note' || node.type === 'asset') continue
				extent = Math.max(extent, -node.position.x, node.position.x + (node.width ?? NODE.width))
				bottom = Math.max(bottom, node.position.y + NODE.height)
			}
		}
		return { span: extent * 2, bottom }
	})
	const scale = $derived(
		bounds.span ? Math.max(width < 480 ? 0.62 : 0.72, Math.min(1, (width - 32) / bounds.span)) : 1
	)
	const inset = $derived(
		bounds.span ? Math.min(116, Math.max(0, (height - bounds.bottom - 80) / 4)) : 0
	)
	$effect(() => {
		;[width, scale, inset]
		untrack(() => resize(width, scale, inset))
	})
	let lastWidth = 0
	let framed = { x: 0, y: 0, zoom: 1 }

	function resize(width: number, zoom: number, inset: number) {
		if (!width) return
		const viewport = getViewport()
		const diff = width - lastWidth
		lastWidth = width
		// Respect manual pan and zoom. Long flows keep the first step below the toolbar.
		if (
			frameTop &&
			viewport.zoom === framed.zoom &&
			viewport.x === framed.x &&
			viewport.y === framed.y
		) {
			framed = { x: width / 2, y: frameTop * (1 - zoom) + inset, zoom }
			setViewport(framed)
		} else if (diff) {
			setViewport({ ...viewport, x: viewport.x + diff / 2 })
		}
	}

	/**
	 * Check if a node is fully visible in the current viewport with margin
	 * @param nodeId - The ID of the node to check
	 * @returns boolean - true if node is fully visible with 20px margin, false otherwise
	 */
	export function isNodeVisible(nodeId: string): boolean {
		const node = nodes.find((n) => n.id === nodeId)
		const viewport = getViewport()
		if (!node || !viewport) return false

		const { x, y, zoom } = viewport
		const nodeX = node.position.x
		const nodeY = node.position.y

		// 20px margin scaled by zoom level
		const margin = 20 / zoom

		// Calculate viewport bounds with margin
		const viewportLeft = -x / zoom + margin
		const viewportTop = -y / zoom + margin
		const viewportRight = viewportLeft + width / zoom - 2 * margin
		const viewportBottom = viewportTop + height / zoom - 2 * margin

		// Calculate node bounds
		const nodeLeft = nodeX
		const nodeTop = nodeY
		const nodeRight = nodeX + (node.width ?? NODE.width)
		const nodeBottom = nodeY + NODE.height

		// Node is visible only if it's completely within viewport bounds with margin
		return (
			nodeLeft > viewportLeft &&
			nodeRight < viewportRight &&
			nodeTop > viewportTop &&
			nodeBottom < viewportBottom
		)
	}
</script>
