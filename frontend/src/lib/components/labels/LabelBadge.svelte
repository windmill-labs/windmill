<script lang="ts">
	import type { Snippet } from 'svelte'
	import { Folder, Tag, X } from 'lucide-svelte'
	import { twMerge } from 'tailwind-merge'
	import Badge from '$lib/components/common/badge/Badge.svelte'
	import { LABEL_CHIP_HOVER, labelIconClass } from './labelColors'
	import { labelCache, labelColorOf, labelWithGroup } from './labelStore'

	interface Props {
		label: string
		/** The workspace the label belongs to — not necessarily the one being navigated. */
		workspace: string | undefined
		/** Marks a label the item gets from its folder: a folder icon replaces the tag. */
		inherited?: boolean
		size?: 'verySmall' | 'small' | 'large'
		clickable?: boolean
		title?: string
		class?: string
		onclick?: (event: MouseEvent) => void
		/**
		 * Renders a remove cross inside the chip. Not combinable with `clickable`: that renders
		 * the chip itself as a button, and a button cannot nest one.
		 */
		onRemove?: (label: string) => void
		/** Trailing content inside the chip. */
		children?: Snippet
	}

	let {
		label,
		workspace,
		inherited = false,
		size = 'small',
		clickable = false,
		title,
		class: clazz = '',
		onclick,
		onRemove,
		children
	}: Props = $props()

	let iconClass = $derived(labelIconClass(labelColorOf($labelCache, workspace, label)))
	let iconSize = $derived(size === 'large' ? 12 : 10)
	let named = $derived(labelWithGroup($labelCache, workspace, label))
</script>

<Badge
	color="subtle"
	small={size === 'small'}
	verySmall={size === 'verySmall'}
	large={size === 'large'}
	{clickable}
	{onclick}
	class={twMerge(
		LABEL_CHIP_HOVER,
		'hover:bg-transparent',
		size === 'verySmall' ? 'px-1' : 'px-1.5',
		clazz
	)}
	title={title ?? (inherited ? `Label inherited from folder: ${named}` : `Label: ${named}`)}
>
	{#if inherited}
		<Folder size={iconSize} class="shrink-0 {iconClass}" />
	{:else}
		<Tag size={iconSize} class="shrink-0 {iconClass}" />
	{/if}
	{label}
	{@render children?.()}
	{#if onRemove}
		<button
			type="button"
			class="-mr-0.5 rounded-sm opacity-60 hover:opacity-100 hover:text-red-500"
			aria-label="Remove label {label}"
			onclick={(e) => {
				e.stopPropagation()
				onRemove?.(label)
			}}
		>
			<X size={10} />
		</button>
	{/if}
</Badge>
