<script lang="ts">
	import { Button } from '$lib/components/common'
	import { ChevronLeft, ChevronRight } from 'lucide-svelte'
	import type { Snippet } from 'svelte'

	let {
		count,
		children,
		onHighlight
	}: {
		count: number
		children: Snippet
		onHighlight: (row: HTMLElement) => void
	} = $props()

	const visible = 3
	let strip: HTMLDivElement
	let first = $state(0)

	function page(direction: -1 | 1) {
		const next = direction === 1 ? Math.floor(first / visible) + 1 : Math.ceil(first / visible) - 1
		const index = Math.min(next * visible, count - visible)
		onHighlight(strip.querySelectorAll<HTMLElement>('[data-step-result]')[index])
		strip.scrollTo({ left: (index * (strip.clientWidth + 4)) / visible })
	}

	function syncScroll() {
		const offset = Math.round((strip.scrollLeft * visible) / (strip.clientWidth + 4))
		const start = Math.min(count - visible, Math.max(0, offset))
		if (first === start) return
		// Only move the highlight if a swipe took it out of view. An arrow may have
		// already highlighted a destination that's still scrolling into view.
		const cards = strip.querySelectorAll<HTMLElement>('[data-step-result]')
		const selected = Array.from(cards).findIndex((card) => card.hasAttribute('data-highlighted'))
		if (
			selected >= first &&
			selected < first + visible &&
			(selected < start || selected >= start + visible)
		) {
			onHighlight(cards[start])
		}
		first = start
	}
</script>

{#snippet arrow(direction: -1 | 1)}
	{@const label = direction === -1 ? 'Newer shortcuts' : 'Older shortcuts'}
	<Button
		variant="subtle"
		unifiedSize="sm"
		iconOnly
		wrapperClasses="absolute top-1 z-10 {direction === -1 ? '-left-2' : '-right-2'}
			opacity-0 motion-safe:transition-opacity duration-100 group-hover/shortcuts:opacity-100
			group-focus-within/shortcuts:opacity-100 [@media(hover:none)]:opacity-100"
		btnClasses="w-[18px] px-0 bg-surface-tertiary/80 shadow-md backdrop-blur-sm
			hover:bg-surface-tertiary focus-visible:bg-surface-tertiary
			before:absolute before:-inset-y-1 before:-inset-x-0.5"
		startIcon={{ icon: direction === -1 ? ChevronLeft : ChevronRight }}
		title={label}
		aria-label={label}
		onClick={() => page(direction)}
	/>
{/snippet}

<div
	role="group"
	aria-label="Quick access"
	class="group/shortcuts relative shrink-0 border-b border-border-light pb-2 mb-1"
>
	{#if first > 0}
		{@render arrow(-1)}
	{/if}
	<div
		bind:this={strip}
		data-step-shortcuts={first}
		onscroll={syncScroll}
		class="grid grid-flow-col auto-cols-[calc((100%_-_0.5rem)/3)] gap-1 overflow-x-auto no-scrollbar snap-x snap-mandatory [&>*]:snap-start motion-safe:scroll-smooth"
	>
		{@render children()}
	</div>
	{#if first + visible < count}
		{@render arrow(1)}
	{/if}
</div>
