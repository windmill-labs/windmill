<!--
@component
Places an uploaded image in the icon's square: drag to move it, wheel or slider to zoom. Zoom 1
fills the square with the image's shorter side; zooming out down to the whole image leaves
transparent margins, for a wide logo.
-->
<script lang="ts">
	import { ZoomIn, ZoomOut } from 'lucide-svelte'
	import { Button } from '$lib/components/common'
	import Modal2 from '$lib/components/common/modal/Modal2.svelte'
	import { sendUserToast } from '$lib/toast'
	import { appIconFromImage, type AppIcon, type IconSource } from '$lib/components/apps/appIcon'

	let {
		source,
		onApply,
		onCancel
	}: {
		source: IconSource
		onApply: (icon: AppIcon) => void
		onCancel: () => void
	} = $props()

	/** The square on screen, and the band around it where the rest of the image shows dimmed. */
	const SIDE = 240
	const MARGIN = 40
	const MAX_ZOOM = 4

	const cover = $derived(SIDE / Math.min(source.width, source.height))
	const minZoom = $derived(
		Math.min(source.width, source.height) / Math.max(source.width, source.height)
	)

	let zoom = $state(1)
	/** The point of the image at the square's center, in fractions of its width and height. */
	let center = $state({ x: 0.5, y: 0.5 })
	let drag = $state<{ id: number; x: number; y: number; from: { x: number; y: number } }>()

	const placed = $derived.by(() => {
		const width = source.width * cover * zoom
		const height = source.height * cover * zoom
		return {
			x: clampAxis(SIDE / 2 - center.x * width, width),
			y: clampAxis(SIDE / 2 - center.y * height, height),
			width,
			height
		}
	})

	/** Larger than the square on an axis, the image covers it; smaller, it stays inside it. */
	function clampAxis(offset: number, size: number): number {
		return size >= SIDE
			? Math.min(0, Math.max(SIDE - size, offset))
			: Math.max(0, Math.min(SIDE - size, offset))
	}

	/** Puts the image's top-left corner at (x, y) in the square, clamped. */
	function moveTo(x: number, y: number, nextZoom = zoom) {
		const width = source.width * cover * nextZoom
		const height = source.height * cover * nextZoom
		zoom = nextZoom
		center = {
			x: (SIDE / 2 - clampAxis(x, width)) / width,
			y: (SIDE / 2 - clampAxis(y, height)) / height
		}
	}

	/** Zooms keeping the image point under `anchor` (square coordinates) where it is. */
	function zoomTo(next: number, anchor = { x: SIDE / 2, y: SIDE / 2 }) {
		const nextZoom = Math.min(MAX_ZOOM, Math.max(minZoom, next))
		const k = nextZoom / zoom
		moveTo(anchor.x - (anchor.x - placed.x) * k, anchor.y - (anchor.y - placed.y) * k, nextZoom)
	}

	function onpointerdown(e: PointerEvent & { currentTarget: HTMLElement }) {
		if (e.button !== 0) return
		e.currentTarget.setPointerCapture(e.pointerId)
		drag = { id: e.pointerId, x: e.clientX, y: e.clientY, from: { x: placed.x, y: placed.y } }
	}

	function onpointermove(e: PointerEvent) {
		if (drag?.id !== e.pointerId) return
		moveTo(drag.from.x + e.clientX - drag.x, drag.from.y + e.clientY - drag.y)
	}

	function onpointerup(e: PointerEvent) {
		if (drag?.id === e.pointerId) drag = undefined
	}

	function onwheel(e: WheelEvent & { currentTarget: HTMLElement }) {
		e.preventDefault()
		const box = e.currentTarget.getBoundingClientRect()
		const lines = e.deltaMode === 1 ? 33 : 1
		// Pinch on a trackpad arrives as ctrl+wheel with small deltas.
		const speed = e.ctrlKey ? 0.01 : 0.0015
		zoomTo(zoom * Math.exp(-e.deltaY * lines * speed), {
			x: e.clientX - box.left - MARGIN,
			y: e.clientY - box.top - MARGIN
		})
	}

	function onkeydown(e: KeyboardEvent) {
		const step = e.shiftKey ? 20 : 4
		const moves: Record<string, [number, number]> = {
			ArrowLeft: [-step, 0],
			ArrowRight: [step, 0],
			ArrowUp: [0, -step],
			ArrowDown: [0, step]
		}
		const move = moves[e.key]
		if (move) moveTo(placed.x + move[0], placed.y + move[1])
		else if (e.key === '+' || e.key === '=') zoomTo(zoom * 1.1)
		else if (e.key === '-') zoomTo(zoom / 1.1)
		else return
		e.preventDefault()
	}

	function apply() {
		try {
			onApply(
				appIconFromImage(source.img, {
					x: placed.x / SIDE,
					y: placed.y / SIDE,
					width: placed.width / SIDE,
					height: placed.height / SIDE
				})
			)
		} catch (e) {
			sendUserToast(`Could not read this image: ${(e as Error).message}`, true)
		}
	}
</script>

{#snippet preview(size: number)}
	{@const k = size / SIDE}
	<div
		class="relative shrink-0 overflow-hidden rounded-[22%] border border-light"
		style="width: {size}px; height: {size}px"
	>
		<img
			src={source.src}
			alt=""
			class="absolute max-w-none"
			style="left: {placed.x * k}px; top: {placed.y * k}px; width: {placed.width *
				k}px; height: {placed.height * k}px"
		/>
	</div>
{/snippet}

<Modal2
	title="Crop the icon"
	bind:isOpen={() => true, (open) => !open && onCancel()}
	fixedWidth="xs"
	fixedHeight="adaptive"
>
	<div class="flex flex-col gap-4">
		<!-- ARIA's `application` role is the one for a surface that handles its own pointer and
		     keys, but Svelte does not count it as interactive. -->
		<!-- svelte-ignore a11y_no_noninteractive_tabindex, a11y_no_noninteractive_element_interactions -->
		<div
			class="relative mx-auto overflow-hidden rounded-md bg-surface-secondary touch-none select-none outline-none focus-visible:ring-2 focus-visible:ring-accent {drag
				? 'cursor-grabbing'
				: 'cursor-grab'}"
			style="width: {SIDE + 2 * MARGIN}px; height: {SIDE + 2 * MARGIN}px"
			role="application"
			aria-label="Icon crop. Drag or use the arrow keys to move the image, scroll or press + and - to zoom."
			tabindex="0"
			{onpointerdown}
			{onpointermove}
			{onpointerup}
			onpointercancel={onpointerup}
			{onwheel}
			{onkeydown}
		>
			<img
				src={source.src}
				alt=""
				draggable="false"
				class="pointer-events-none absolute max-w-none"
				style="left: {MARGIN + placed.x}px; top: {MARGIN +
					placed.y}px; width: {placed.width}px; height: {placed.height}px"
			/>
			<!-- The badge's own shape: everything outside it is dimmed, since the icon never shows it. -->
			<div
				class="pointer-events-none absolute rounded-[22%] ring-1 ring-white/80"
				style="left: {MARGIN}px; top: {MARGIN}px; width: {SIDE}px; height: {SIDE}px; box-shadow: 0 0 0 {MARGIN +
					SIDE}px rgb(0 0 0 / 0.5)"
			></div>
		</div>

		<div class="flex items-center gap-2 px-6">
			<ZoomOut size={14} class="shrink-0 text-secondary" />
			<input
				type="range"
				class="grow"
				aria-label="Zoom"
				min={minZoom}
				max={MAX_ZOOM}
				step="0.01"
				value={zoom}
				oninput={(e) => zoomTo(+e.currentTarget.value)}
			/>
			<ZoomIn size={14} class="shrink-0 text-secondary" />
		</div>

		<div class="flex items-center justify-between gap-3">
			<div class="flex items-end gap-3">
				{@render preview(48)}
				{@render preview(18)}
			</div>
			<div class="flex gap-2">
				<Button variant="default" unifiedSize="md" onclick={onCancel}>Cancel</Button>
				<Button variant="accent" unifiedSize="md" onclick={apply}>Use image</Button>
			</div>
		</div>
	</div>
</Modal2>
