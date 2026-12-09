<script lang="ts">
	import type { Snippet } from 'svelte'
	import { Folder, Tag, X } from 'lucide-svelte'
	import { twMerge } from 'tailwind-merge'
	import Badge from '$lib/components/common/badge/Badge.svelte'
	import { labelBadgeColor } from './labelColors'
	import { labelCache, labelColorOf, labelGroupOf } from './labelStore'

	interface Props {
		label: string
		/** The workspace the label belongs to — not necessarily the one being navigated. */
		workspace: string | undefined
		/** Marks a label the item gets from its folder. Renders the folder icon. */
		inherited?: boolean
		tagIcon?: boolean
		size?: 'verySmall' | 'small' | 'large'
		clickable?: boolean
		selected?: boolean
		title?: string
		class?: string
		onclick?: (event: MouseEvent) => void
		/**
		 * Renders a remove cross inside the chip, so it carries the chip's own
		 * colour instead of sitting next to it. Not combinable with `clickable`:
		 * that renders the chip itself as a button, and a button cannot nest one.
		 */
		onRemove?: (label: string) => void
		/** Trailing content inside the chip. */
		children?: Snippet
	}

	let {
		label,
		workspace,
		inherited = false,
		tagIcon = false,
		size = 'small',
		clickable = false,
		selected = false,
		title,
		class: clazz = '',
		onclick,
		onRemove,
		children
	}: Props = $props()

	let color = $derived(labelBadgeColor(labelColorOf($labelCache, workspace, label)))
	let group = $derived(labelGroupOf($labelCache, workspace, label))
	let named = $derived(group ? `${label} (${group})` : label)
</script>

<Badge
	{color}
	small={size === 'small'}
	verySmall={size === 'verySmall'}
	large={size === 'large'}
	{selected}
	{clickable}
	{onclick}
	class={twMerge('px-1', clazz)}
	title={title ?? (inherited ? `Label inherited from folder: ${named}` : `Label: ${named}`)}
>
	{#if inherited}
		<Folder size={10} class="mr-0.5 shrink-0" />
	{:else if tagIcon}
		<Tag size={10} class="inline -mt-px shrink-0" />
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
