<script lang="ts">
	import FlowSketch from './FlowSketch.svelte'
	import type { SketchSource } from './sketchSource'

	let { load }: { load: SketchSource } = $props()
	let visible = $state(false)

	// A Home row can continue well past the right edge of its scroller.
	function whenVisible(node: HTMLElement) {
		const observer = new IntersectionObserver(([entry]) => {
			visible = entry.isIntersecting
		})
		observer.observe(node)
		return () => observer.disconnect()
	}
</script>

<span class="flex h-16 min-w-0 items-center gap-1" {@attach whenVisible}>
	{#if visible}
		{#await load() then sketch}
			{#if sketch?.steps.length}
				{@const first = sketch.steps[0]}
				{@const last = sketch.steps[sketch.steps.length - 1]}
				<span class="flex min-w-0 grow flex-col text-2xs leading-4 text-secondary">
					{#if first === last}
						<span class="truncate">{first.title}</span>
					{:else}
						<span class="truncate"
							><span class="inline-block w-7">First </span>{first.title}</span
						>
						<span class="truncate"
							><span class="inline-block w-7">Last </span>{last.title}</span
						>
					{/if}
					<span class="mt-1">{sketch.count} {sketch.count === 1 ? 'step' : 'steps'}</span>
				</span>
				<span class="flex w-14 shrink-0 justify-center">
					<FlowSketch {sketch} small />
				</span>
			{:else}
				<span class="text-2xs text-secondary"
					>{sketch ? 'No steps yet' : 'Preview unavailable'}</span
				>
			{/if}
		{/await}
	{/if}
</span>
