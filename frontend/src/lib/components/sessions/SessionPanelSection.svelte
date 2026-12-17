<script lang="ts">
	import type { Snippet } from 'svelte'
	import { ChevronDown } from 'lucide-svelte'
	import { slide } from 'svelte/transition'
	import { Button } from '$lib/components/common'
	import ScrollFade from '$lib/components/ScrollFade.svelte'
	import Badge from '$lib/components/common/badge/Badge.svelte'

	// One block of the session panel: a heading, then its list. The heading folds the list
	// away, and a folded section shows at the end of its heading, in badges, what it hides.
	let {
		heading,
		count,
		summary,
		footer,
		children
	}: {
		heading: string
		count?: number
		/** In place of the count: a status a number cannot carry. */
		summary?: Snippet
		/** Below the list, outside its scroll. */
		footer?: Snippet
		children: Snippet
	} = $props()

	let expanded = $state(true)
	let listHeight = $state(0)
	let footerHeight = $state(0)
	let scroller = $state<HTMLElement | undefined>(undefined)

	// The panel shares its height among its sections, each scrolling its own list. A section
	// keeps its heading, its footer and about a row and a half, so a long one can't squeeze
	// the others down to their headings, and five of them still fit a short window.
	const KEPT_LIST_PX = 44
	const HEADING_PX = 24
	const minHeight = $derived(
		expanded ? HEADING_PX + Math.min(listHeight, KEPT_LIST_PX) + footerHeight : HEADING_PX
	)
</script>

<section class="group/section flex shrink flex-col gap-1" style:min-height="{minHeight}px">
	<h3 class="flex shrink-0">
		<Button
			variant="subtle"
			unifiedSize="2xs"
			aria-expanded={expanded}
			onClick={() => (expanded = !expanded)}
			wrapperClasses="min-w-0 flex-1"
			btnClasses="h-5 w-full min-w-0 justify-start gap-1.5 p-0 text-2xs font-normal text-secondary bg-transparent hover:bg-transparent hover:text-primary focus-visible:ring-0 focus-visible:text-primary"
		>
			<span class="truncate">{heading}</span>
			<ChevronDown
				size={12}
				class="shrink-0 transition-transform duration-150 {expanded ? '' : '-rotate-90'}"
			/>
			{#if !expanded}
				<!-- At the end of the line: what the folded list holds. -->
				<span class="ml-auto flex min-w-0 shrink-0 items-center gap-1">
					{#if summary}
						{@render summary()}
					{:else if count !== undefined}
						<Badge small color="gray" baseClass="tabular-nums">{count}</Badge>
					{/if}
				</span>
			{/if}
		</Button>
	</h3>
	{#if expanded}
		<div transition:slide={{ duration: 120 }} class="flex min-h-0 flex-col">
			<div class="relative -mx-2 flex min-h-0 flex-col">
				<!-- The padding gives the rows' own -mx-2 hover background room inside the scroll.
				     `relative` makes the scroll clip the rows' absolute children (sr-only labels);
				     unclipped, they stretch the panel past its height. -->
				<div
					bind:this={scroller}
					class="relative min-h-0 overflow-y-auto overflow-x-hidden px-2 scrollbar-subtle"
				>
					<div bind:offsetHeight={listHeight}>
						{@render children()}
					</div>
				</div>
				<ScrollFade {scroller} from="from-surface-tertiary" />
				<ScrollFade {scroller} edge="bottom" from="from-surface-tertiary" />
			</div>
			{#if footer}
				<div class="shrink-0 pt-2" bind:offsetHeight={footerHeight}>
					{@render footer()}
				</div>
			{/if}
		</div>
	{/if}
</section>
