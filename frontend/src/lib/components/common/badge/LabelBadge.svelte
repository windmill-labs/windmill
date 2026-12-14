<script lang="ts">
	import type { Snippet } from 'svelte'
	import { LABEL_CHIP_HOVER } from '$lib/components/labels/labelColors'
	import Badge from './Badge.svelte'
	import type { BadgeColor, BadgeIconProps } from './model'

	/**
	 * How a label, an owner or a folder reads wherever an item is tagged with it: the row's own
	 * labels and Home's quick filters both draw it, so the two cannot drift apart.
	 */
	interface Props {
		icon?: BadgeIconProps['icon']
		/** Colors the icon alone, as a label's own color is drawn. */
		iconClass?: string
		color?: BadgeColor
		title?: string
		/** Makes it a filter: clickable, and marked with × once selected. */
		onclick?: (event: MouseEvent) => void
		selected?: boolean
		children?: Snippet
	}

	let {
		icon: Icon,
		iconClass = '',
		color = 'subtle',
		title,
		onclick,
		selected = false,
		children
	}: Props = $props()

	// A chip without a background gets none on hover either: its text and icon brighten instead.
	let highlight = $derived(color === 'subtle' && !selected)
</script>

<Badge
	{color}
	{title}
	{onclick}
	clickable={!!onclick}
	{selected}
	class="inline-flex items-center gap-1 px-1.5 align-middle {highlight
		? `${LABEL_CHIP_HOVER} hover:bg-transparent`
		: ''}"
>
	{#if Icon}
		<Icon size={12} class="shrink-0 {iconClass}" />
	{/if}
	{@render children?.()}
	{#if selected}&cross;{/if}
</Badge>
