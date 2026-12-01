<script lang="ts">
	import { setLicense } from '$lib/enterpriseUtils'
	import { twMerge } from 'tailwind-merge'
	import { Loader2 } from 'lucide-svelte'
	import LoginPageHeader from './LoginPageHeader.svelte'

	interface Props {
		subtitle?: string | undefined
		/** Rendered under the title, for a subtitle that needs markup (a link, say).
		 * Sits below `subtitle` when both are given. */
		subtitleSnippet?: import('svelte').Snippet
		title?: string
		large?: boolean
		centerVertically?: boolean
		loading?: boolean
		containOverflow?: boolean
		/** The Windmill version and update notice in the header. */
		showVersion?: boolean
		/** Set on the pages that render inside the app shell, under the page header: there the
		 * window is not the card's box, and taking the whole of it pushes 44px past the bottom. */
		inPage?: boolean
		/** Off for content that is a card of its own, which the box would frame a second time. */
		box?: boolean
		children?: import('svelte').Snippet
	}

	let {
		subtitle = undefined,
		subtitleSnippet = undefined,
		title = 'Windmill',
		large = false,
		centerVertically = true,
		loading = false,
		containOverflow = false,
		showVersion = true,
		inPage = false,
		box = true,
		children
	}: Props = $props()

	setLicense()

	let height = $state(0)
</script>

<div
	class="flex justify-center {inPage
		? 'h-full'
		: 'h-screen'} p-4 relative bg-surface-secondary {containOverflow
		? 'overflow-hidden'
		: 'overflow-auto'}"
	style="scrollbar-gutter: stable both-edges;"
	bind:clientHeight={height}
>
	<!-- Centred with auto margins, not `items-center` on the scroller: a card taller than the
		window would overflow both ways, and its top would be out of scroll reach. -->
	<div
		class={twMerge(
			'flex flex-col gap-2 items-center w-full pb-8',
			centerVertically && 'my-auto',
			containOverflow ? 'min-h-0' : 'h-fit',
			containOverflow ? '' : height > 1080 ? 'pt-28' : 'pt-12'
		)}
	>
		<div class="mb-4">
			<!-- The mark moved to the header, so a page that is only waiting (logging out,
				redirecting) needs its own thing that moves. -->
			<h1
				class="flex items-center justify-center gap-2 text-center text-lg text-emphasis font-semibold"
			>
				{title}
				{#if loading}
					<Loader2 size={16} class="animate-spin shrink-0 text-secondary" />
				{/if}
			</h1>
			{#if subtitle}
				<p class="text-xs font-normal text-primary text-center mt-2">
					{subtitle}
				</p>
			{/if}
			{#if subtitleSnippet}
				<div class="text-center mt-2">{@render subtitleSnippet()}</div>
			{/if}
		</div>

		{#if children}
			<div
				class="w-full {large ? 'max-w-5xl' : 'max-w-[640px]'} z-10 {box
					? 'rounded-md bg-surface p-4 sm:py-8 sm:px-10'
					: ''} {containOverflow ? 'flex-1 min-h-0 flex flex-col' : ''}"
			>
				{@render children()}
			</div>
		{/if}
	</div>

	<LoginPageHeader {showVersion} />
</div>
