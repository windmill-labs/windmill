<script lang="ts">
	import type { Snippet } from 'svelte'
	import { fade } from 'svelte/transition'
	import { twMerge } from 'tailwind-merge'

	interface Props {
		/** Re-render and crossfade whenever this changes — usually the selected tab. */
		key: unknown
		class?: string
		/** The outgoing content leaves at once and only the new one fades in, for content that
		 *  registers itself on mount: run next to its successor during the fade, its cleanup
		 *  would undo what the successor just registered. */
		exclusive?: boolean
		children: Snippet
	}

	let { key, class: clazz = '', exclusive = false, children }: Props = $props()
</script>

<!-- Both panels share one grid cell while the crossfade runs: stacked in normal flow
	 the outgoing one would push the incoming one down for the length of the fade. -->
<div class={twMerge('grid [&>*]:col-start-1 [&>*]:row-start-1', clazz)}>
	{#key key}
		<!-- min-w-0: a grid item defaults to min-width:auto, which lets a wide table push
			 past the container instead of scrolling inside its own overflow-x-auto. min-h-0
			 does the same for a container of fixed height whose content scrolls inside. -->
		<div
			class="min-h-0 min-w-0"
			in:fade={{ duration: 90, delay: exclusive ? 0 : 50 }}
			out:fade={{ duration: exclusive ? 0 : 50 }}
		>
			{@render children()}
		</div>
	{/key}
</div>
