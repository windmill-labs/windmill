<script lang="ts">
	import type { Snippet } from 'svelte'
	import ScrollFade from '$lib/components/ScrollFade.svelte'

	// A group of the session panel under a heading ("In this session", "Context"). A group
	// that scrolls takes the height the panel has left and scrolls inside itself, keeping
	// about three rows, so the panel never grows past its box and the groups below it stay
	// in sight.
	let {
		heading,
		scroll = false,
		children
	}: {
		heading: string
		scroll?: boolean
		children: Snippet
	} = $props()

	const HEADING_PX = 24
	const KEPT_PX = 84
	let contentHeight = $state(0)
	let scroller = $state<HTMLElement | undefined>(undefined)
</script>

<section
	class="flex flex-col {scroll ? 'shrink' : 'shrink-0'}"
	style:min-height={scroll ? `${HEADING_PX + Math.min(contentHeight, KEPT_PX)}px` : undefined}
>
	<h3 class="shrink-0 pb-1 text-2xs font-normal text-secondary">{heading}</h3>
	{#if scroll}
		<div class="relative -mx-2 flex min-h-0 flex-col">
			<!-- The padding gives the rows' own -mx-2 hover background room inside the scroll.
			     `relative` makes the scroll clip the rows' absolute children (sr-only labels);
			     unclipped, they stretch the panel past its height. -->
			<div
				bind:this={scroller}
				class="relative min-h-0 overflow-y-auto overflow-x-hidden px-2 scrollbar-subtle"
			>
				<div bind:offsetHeight={contentHeight}>{@render children()}</div>
			</div>
			<ScrollFade {scroller} from="from-surface-tertiary" />
			<ScrollFade {scroller} edge="bottom" from="from-surface-tertiary" />
		</div>
	{:else}
		{@render children()}
	{/if}
</section>
