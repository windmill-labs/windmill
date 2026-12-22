<script lang="ts">
	import type { Snippet } from 'svelte'
	import { X } from 'lucide-svelte'
	import { fly } from 'svelte/transition'
	import { twMerge } from 'tailwind-merge'
	import { Button } from '$lib/components/common'
	import { useReducedMotion } from '$lib/svelte5Utils.svelte'

	interface Props {
		/** What is selected, as the bar says it. */
		label: string
		onExit: () => void
		/** Where the bar floats: at the bottom of the page by default. */
		class?: string
		/** The actions on the selection. */
		children: Snippet
	}

	let { label, onExit, class: className = '', children }: Props = $props()

	let reducedMotion = useReducedMotion()
</script>

<!-- Centred by the wrapper rather than by a translate on the bar itself: `fly`
     composes its slide onto whatever transform the element already has, and a
     captured `-translate-x-1/2` would be stale the moment the bar's width
     changed mid-animation. -->
<div
	class={twMerge(
		'fixed bottom-6 inset-x-0 z-40 flex justify-center pointer-events-none',
		className
	)}
>
	<div
		transition:fly={{ y: 32, duration: reducedMotion.val ? 0 : 200 }}
		class="pointer-events-auto flex items-center gap-2 rounded-md border bg-surface px-3 py-2 shadow-lg"
	>
		<span class="text-xs font-semibold text-emphasis whitespace-nowrap">{label}</span>
		<div class="h-4 border-l"></div>
		{@render children()}
		<div class="h-4 border-l"></div>
		<Button
			variant="subtle"
			unifiedSize="sm"
			iconOnly
			startIcon={{ icon: X }}
			title="Cancel selection (Esc)"
			onclick={onExit}
		/>
	</div>
</div>
