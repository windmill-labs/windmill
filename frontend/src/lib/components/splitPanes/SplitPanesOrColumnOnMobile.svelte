<script lang="ts">
	import { Pane, Splitpanes } from 'svelte-splitpanes'
	import SplitPanesWrapper from './SplitPanesWrapper.svelte'
	import AnimatedPane from './AnimatedPane.svelte'

	interface Props {
		leftPaneSize?: number
		leftPaneMinSize?: number
		rightPaneSize?: number
		rightPaneMinSize?: number
		rightPaneIsFirstInCol?: boolean
		/** Makes the right pane collapsible: it slides open and shut as this changes. */
		rightPaneOpened?: boolean
		left_pane?: import('svelte').Snippet
		right_pane?: import('svelte').Snippet
	}

	let {
		leftPaneSize = 30,
		leftPaneMinSize = 25,
		rightPaneSize = 70,
		rightPaneMinSize = 25,
		rightPaneIsFirstInCol = false,
		rightPaneOpened,
		left_pane,
		right_pane
	}: Props = $props()

	let clientWidth = $state(window.innerWidth)
	const collapsible = $derived(rightPaneOpened !== undefined)
</script>

<main class="flex-grow w-full overflow-y-auto" bind:clientWidth>
	{#if clientWidth >= 768}
		<SplitPanesWrapper class="hidden md:block">
			<Splitpanes>
				<!-- Sizeless beside a collapsible pane, so it takes whatever width that one leaves. -->
				<Pane size={collapsible ? undefined : leftPaneSize} minSize={leftPaneMinSize}>
					{@render left_pane?.()}
				</Pane>
				{#if collapsible}
					<AnimatedPane
						size={rightPaneSize}
						minSize={rightPaneMinSize}
						duration={180}
						opened={!!rightPaneOpened}
					>
						{@render right_pane?.()}
					</AnimatedPane>
				{:else}
					<Pane size={rightPaneSize} minSize={rightPaneMinSize}>
						{@render right_pane?.()}
					</Pane>
				{/if}
			</Splitpanes>
		</SplitPanesWrapper>
	{:else if collapsible}
		<!-- Stacked, the left pane would grow to its full length and push the right one out of
		     sight, so the open pane takes the whole height instead. The left pane is hidden rather
		     than unmounted to keep its scroll position; the right one unmounts, as it does above. -->
		<div class="h-full" class:hidden={rightPaneOpened}>{@render left_pane?.()}</div>
		{#if rightPaneOpened}<div class="h-full">{@render right_pane?.()}</div>{/if}
	{:else}
		<div class="flex flex-col">
			{#if rightPaneIsFirstInCol}
				{@render right_pane?.()}
				{@render left_pane?.()}
			{:else}
				{@render left_pane?.()}
				{@render right_pane?.()}
			{/if}
		</div>
	{/if}
</main>
