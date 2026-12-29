<script module lang="ts">
	export const SUBTLE_PANEL_TITLE = 'font-normal text-hint text-2xs'
</script>

<script lang="ts">
	import { untrack } from 'svelte'
	import { Button } from '$lib/components/common'
	import { classNames } from '$lib/utils'
	import { twMerge } from 'tailwind-merge'
	import { ChevronDown, ChevronRight } from 'lucide-svelte'
	import Tooltip from '../../../../Tooltip.svelte'

	interface Props {
		title: string
		noPadding?: boolean
		fullHeight?: boolean
		titlePadding?: string
		titleClass?: string
		tooltip?: string
		documentationLink?: string | undefined
		id?: string | undefined
		class?: string | undefined
		action?: import('svelte').Snippet
		children?: import('svelte').Snippet
		size?: 'lg' | 'md' | 'sm' | 'xs'
		collapsible?: boolean
		initiallyCollapsed?: boolean
	}

	let {
		title,
		noPadding = false,
		fullHeight = true,
		titlePadding = '',
		titleClass = 'font-semibold',
		tooltip = '',
		documentationLink = undefined,
		id = undefined,
		class: clazz = undefined,
		action,
		children,
		size = 'xs',
		collapsible = false,
		initiallyCollapsed = false
	}: Props = $props()

	function textSize() {
		switch (size) {
			case 'lg':
				return 'text-lg'
			case 'md':
				return 'text-md'
			case 'sm':
				return 'text-sm'
			case 'xs':
			default:
				return 'text-xs'
		}
	}

	let collapsed = $state(untrack(() => initiallyCollapsed))
</script>

<div
	class={classNames(
		clazz,
		'flex flex-col gap-2 items-start',
		noPadding ? '' : 'p-3',
		fullHeight ? 'h-full' : ''
	)}
	{id}
>
	<div class="flex justify-between flex-wrap items-center w-full gap-1">
		<div
			class={twMerge(
				textSize(),
				'inline-flex items-center text-primary gap-1',
				titleClass,
				titlePadding
			)}
		>
			{#if collapsible}
				<Button
					type="button"
					variant="subtle"
					unifiedSize="2xs"
					wrapperClasses="-ml-1"
					btnClasses={twMerge('gap-1', textSize(), titleClass)}
					endIcon={{ icon: collapsed ? ChevronRight : ChevronDown }}
					aria-expanded={!collapsed}
					onclick={() => (collapsed = !collapsed)}
				>
					{title}
				</Button>
			{:else}
				<span class="truncate">{title}</span>
			{/if}
			{#if tooltip}
				<Tooltip {documentationLink}>
					{tooltip}
				</Tooltip>
			{/if}
		</div>
		{@render action?.()}
	</div>
	{#if !collapsed}
		{@render children?.()}
	{/if}
</div>
