<script lang="ts">
	import { twMerge } from 'tailwind-merge'
	import { ChevronDown, ChevronRight } from 'lucide-svelte'
	import { Button } from './common'

	interface Props {
		id: string
		isCollapsible: boolean
		hideHeader?: boolean
		isCurrent: (id: string) => boolean
		isExpanded: (id: string) => boolean
		toggleExpanded: (id: string) => void
		children: import('svelte').Snippet
		label: import('svelte').Snippet
		trailing?: import('svelte').Snippet
		select: (id: string) => void
	}

	let {
		id,
		isCollapsible,
		hideHeader = false,
		isCurrent,
		isExpanded,
		toggleExpanded,
		children,
		label,
		trailing,
		select
	}: Props = $props()

	const expanded = $derived(isExpanded(id))

	function handleClick() {
		if (isCollapsible) {
			toggleExpanded(id)
		}
		select(id)
	}
</script>

<li class="min-w-0 list-none">
	{#if !hideHeader}
		<div
			role="treeitem"
			aria-selected={isCurrent(id)}
			aria-expanded={isCollapsible ? expanded : undefined}
			class={twMerge(
				'group/row flex flex-wrap items-center justify-end gap-x-2 rounded-md pr-2 py-0.5 text-xs text-primary focus-visible:ring-inset focus-visible:ring-2',
				isCurrent(id) && id !== 'flow-root' ? 'bg-surface-accent-selected/60' : ''
			)}
			tabindex="-1"
			data-nav-id={id}
			onfocus={() => select(id)}
		>
			{#if isCollapsible}
				<Button
					variant="subtle"
					unifiedSize="sm"
					wrapperClasses="grow shrink basis-32 min-w-0"
					btnClasses="justify-start h-auto min-h-7 px-2 py-1 text-left"
					tabindex="-1"
					data-nav-toggle
					aria-expanded={expanded}
					onClick={handleClick}
				>
					{#if expanded}
						<ChevronDown size={16} class="shrink-0 text-secondary" />
					{:else}
						<ChevronRight size={16} class="shrink-0 text-secondary" />
					{/if}
					{@render label()}
				</Button>
			{:else}
				<div
					class="flex grow basis-32 items-center gap-2 min-w-0 min-h-7 {id === 'flow-root'
						? 'pl-3'
						: 'pl-8'}"
				>
					{@render label()}
				</div>
			{/if}
			{@render trailing?.()}
		</div>
	{/if}
	{#if hideHeader || expanded || !isCollapsible}
		<div class={hideHeader || id === 'flow-root' ? '' : 'ml-4'}>
			{@render children()}
		</div>
	{/if}
</li>
