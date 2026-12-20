<script lang="ts">
	import { fromStore } from 'svelte/store'
	import type { HTMLAnchorAttributes } from 'svelte/elements'
	import type { Snippet } from 'svelte'
	import { conditionalMelt } from '$lib/utils'
	import MeltButton from './meltComponents/MeltButton.svelte'
	import Tooltip from './meltComponents/Tooltip.svelte'

	let {
		class: className,
		children,
		preview,
		onClick,
		...link
	}: Pick<HTMLAnchorAttributes, 'href' | 'aria-label' | 'target' | 'rel'> & {
		class: string
		children: Snippet
		preview: Snippet
		onClick?: (event: MouseEvent) => void
	} = $props()
</script>

<Tooltip
	openDelay={550}
	placement="bottom-start"
	fitViewport
	customBgClass="bg-surface-tertiary p-3 max-sm:p-2 border max-h-[inherit] max-w-[min(26rem,calc(100vw-2rem))]"
	text={preview}
>
	{#snippet customTrigger(trigger, close)}
		{#if link.href}
			{@const attributes = fromStore(trigger)}
			<a
				use:conditionalMelt={trigger}
				{...attributes.current}
				{...link}
				class={className}
				onclick={(e) => {
					close()
					onClick?.(e)
				}}>{@render children()}</a
			>
		{:else}
			<MeltButton type="button" class={className} meltElement={trigger} onClick={close}
				>{@render children()}</MeltButton
			>
		{/if}
	{/snippet}
</Tooltip>
