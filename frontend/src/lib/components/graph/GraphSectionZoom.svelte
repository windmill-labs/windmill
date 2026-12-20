<script lang="ts">
	import {
		getViewportForBounds,
		useStore,
		useSvelteFlow,
		ViewportPortal,
		type Node,
		type Viewport
	} from '@xyflow/svelte'
	import { tick } from 'svelte'
	import { on } from 'svelte/events'
	import { prefersReducedMotion } from 'svelte/motion'
	import type { FlowModule } from '$lib/gen'
	import { NODE } from './util'
	import { SUBFLOW_END_SUFFIX } from './compoundLayout'
	import SectionZoomGrip from './SectionZoomGrip.svelte'

	let {
		nodes,
		hidden,
		columnWidth
	}: {
		nodes: Node[]
		hidden: boolean
		columnWidth?: number
	} = $props()

	const store = $derived(useStore())
	const { getViewport, setViewport } = useSvelteFlow()
	let layer: HTMLElement | undefined
	let hovered = $state<string>()
	type View = { id: string; viewport: Viewport; width: number; height: number }
	let previous = $state.raw<View[]>([])
	const current = $derived(previous.at(-1)?.id)
	const motion = $derived({
		duration: prefersReducedMotion.current ? 0 : 210,
		interpolate: 'linear' as const
	})

	// Compound layout already knows which boxes contain the branches, including empty paths.
	const sections = $derived.by(() => {
		const byId = new Map(nodes.map((n) => [n.id, n]))
		const boxes: {
			id: string
			label: string
			x: number
			y: number
			width: number
			height: number
			frameY: number
			frameHeight: number
		}[] = []
		for (const { id, data, position, width, type, measured } of nodes) {
			if (typeof data.wrapperWidth !== 'number') continue
			const end = byId.get(id + (type === 'subflowBound' ? SUBFLOW_END_SUFFIX : '-end'))
			if (!end) continue
			const module = data.module as FlowModule | undefined
			const label = module?.summary || String(data.summary || data.label || id)
			let span = data.wrapperWidth
			if (columnWidth && span > NODE.width) {
				const lanes = Math.round((span + NODE.gap.horizontal) / (NODE.width + NODE.gap.horizontal))
				if (lanes > 1) span = lanes * (columnWidth + 16) - 16
			}
			const pad = columnWidth ? 6 : 12
			const frameY = position.y + (measured?.height ?? NODE.height) / 2
			const endHeight = end.measured?.height ?? NODE.height
			// A loop ends on its "Loop results" label, which has no background to hide a line behind
			// it, so the frame takes the label in whole.
			const endsOnLabel = end.type === 'forLoopEnd' || end.type === 'whileLoopEnd'
			boxes.push({
				id,
				label,
				x: position.x + ((width ?? NODE.width) - span) / 2 - pad,
				y: position.y - pad,
				width: span + pad * 2,
				height: end.position.y + endHeight - position.y + pad * 2,
				// Drawn like a group or an expanded subflow: from the middle of the section's first
				// node to the middle of its last, behind them.
				frameY,
				frameHeight: end.position.y + (endsOnLabel ? endHeight + 4 : endHeight / 2) - frameY
			})
		}
		return boxes.sort((a, b) => a.width * a.height - b.width * b.height)
	})

	const frames = $derived.by(() => {
		if (hidden) return []
		const { x, y, zoom } = store.viewport
		return sections.flatMap((s) => {
			const left = x + s.x * zoom
			const top = y + s.y * zoom
			const right = left + s.width * zoom
			const bottom = top + s.height * zoom
			// Both ends of the canvas have floating controls. A cropped frame still needs
			// an unobstructed corner for its zoom action.
			const edge = 56
			if (right < 36 || left > store.width - 36 || bottom < edge || top > store.height - edge)
				return []
			const clampedTop = Math.max(top, edge)
			return [
				{
					...s,
					left,
					bottom,
					right: Math.min(right, store.width - 18),
					top: clampedTop,
					gripTop: Math.max(0, y + s.frameY * zoom - clampedTop)
				}
			]
		})
	})

	function track(node: HTMLElement) {
		layer = node
		const canvas = node.parentElement!
		const locate = (event: PointerEvent) => {
			if (event.target instanceof Element && event.target.closest('[data-zoom-frame]')) return
			if (hidden || (event.buttons && event.type === 'pointermove')) {
				hovered = undefined
				return
			}
			const rect = node.getBoundingClientRect()
			const x = event.clientX - rect.left
			const y = event.clientY - rect.top
			hovered = frames.find(
				(box) => x >= box.left - 6 && x <= box.right + 6 && y >= box.top - 6 && y <= box.bottom + 6
			)?.id
		}
		const move = on(canvas, 'pointermove', locate)
		const down = on(canvas, 'pointerdown', locate)
		const leave = on(canvas, 'pointerleave', (event) => {
			// A touch leaves on lift. Keep the corner available for the next tap.
			if (event.pointerType !== 'touch') hovered = undefined
		})
		const focus = on(node, 'focusin', (event) => {
			if (event.target instanceof Element) {
				hovered = event.target.closest<HTMLElement>('[data-canvas-section]')?.dataset.canvasSection
			}
		})
		const blur = on(node, 'focusout', () => (hovered = undefined))
		return () => {
			layer = undefined
			move()
			down()
			leave()
			focus()
			blur()
		}
	}

	async function zoomTo(id: string) {
		const target = sections.find((s) => s.id === id)
		if (!target || current === id) return
		previous = [
			...previous,
			{ id, viewport: getViewport(), width: store.width, height: store.height }
		]
		hovered = undefined
		await tick()
		const viewport = getViewportForBounds(
			target,
			store.width,
			store.height,
			store.minZoom,
			store.maxZoom,
			{ x: '38px', y: '68px' }
		)
		await setViewport(viewport, motion)
	}

	export function back() {
		const last = previous.at(-1)
		if (!last) return false
		previous = previous.slice(0, -1)
		hovered = undefined
		const { x, y, zoom } = last.viewport
		const active = document.activeElement
		void setViewport(
			{
				x: x + (store.width - last.width) / 2,
				y: y + (store.height - last.height) / 2,
				zoom
			},
			motion
		).then(async () => {
			await tick()
			if (
				!layer?.isConnected ||
				(document.activeElement !== active && document.activeElement !== document.body)
			)
				return
			layer
				.querySelector<HTMLElement>(`[data-canvas-section="${CSS.escape(last.id)}"] button`)
				?.focus({ preventScroll: true })
		})
		return true
	}
</script>

{#each sections as section (section.id)}
	{#if !hidden && (hovered === section.id || (!hovered && current === section.id))}
		<ViewportPortal target="back">
			<div
				class="pointer-events-none absolute rounded-lg bg-surface-selected/10 outline outline-1 -outline-offset-1 outline-border-selected"
				style:transform="translate({section.x}px, {section.frameY}px)"
				style:width="{section.width}px"
				style:height="{section.frameHeight}px"
			></div>
		</ViewportPortal>
	{/if}
{/each}

<div class="pointer-events-none absolute inset-0 overflow-hidden" {@attach track}>
	{#each frames as box (box.id)}
		<div
			data-canvas-section={box.id}
			class="absolute"
			style:left="{box.left}px"
			style:top="{box.top}px"
			style:width="{box.right - box.left}px"
			style:height="{box.bottom - box.top}px"
		>
			<SectionZoomGrip
				outline={false}
				gripTop={box.gripTop}
				label={box.label}
				active={hovered === box.id || (!hovered && current === box.id)}
				restore={current === box.id}
				onZoom={() => (current === box.id ? back() : zoomTo(box.id))}
			/>
		</div>
	{/each}
</div>
