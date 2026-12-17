<script lang="ts">
	import type { Snippet } from 'svelte'
	import { ChevronDown } from 'lucide-svelte'
	import { slide } from 'svelte/transition'
	import { Button } from '$lib/components/common'

	// One block of the session panel: a heading, then its list. The heading folds the list
	// away, and a folded section says beside its heading what it hides.
	let {
		heading,
		count,
		summary,
		children
	}: {
		heading: string
		count?: number
		/** In place of the count: a status a number cannot carry. */
		summary?: Snippet
		children: Snippet
	} = $props()

	let expanded = $state(true)
</script>

<section class="group/section flex flex-col gap-1">
	<h3 class="flex">
		<Button
			variant="subtle"
			unifiedSize="2xs"
			aria-expanded={expanded}
			onClick={() => (expanded = !expanded)}
			wrapperClasses="min-w-0"
			btnClasses="h-4 w-auto min-w-0 justify-start gap-1.5 p-0 text-2xs font-normal text-secondary bg-transparent hover:bg-transparent hover:text-primary focus-visible:ring-0 focus-visible:text-primary"
		>
			<span class="truncate">{heading}</span>
			{#if !expanded}
				<span class="flex shrink-0 items-center font-normal text-hint">
					{#if summary}
						{@render summary()}
					{:else if count !== undefined}
						<span class="tabular-nums">{count}</span>
					{/if}
				</span>
			{/if}
			<ChevronDown
				size={12}
				class="shrink-0 transition-[transform,opacity] duration-150 {expanded
					? 'opacity-0 group-hover/section:opacity-100 group-has-[:focus-visible]/section:opacity-100'
					: '-rotate-90'}"
			/>
		</Button>
	</h3>
	{#if expanded}
		<div transition:slide={{ duration: 120 }}>
			{@render children()}
		</div>
	{/if}
</section>
