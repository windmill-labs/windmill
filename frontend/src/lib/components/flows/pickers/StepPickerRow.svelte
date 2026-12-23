<script lang="ts">
	import { Button } from '$lib/components/common'
	import type { ButtonType } from '$lib/components/common/button/model'
	import { ChevronRight, CornerDownLeft } from 'lucide-svelte'
	import type { Snippet } from 'svelte'

	interface Props {
		id?: string
		label: string
		value?: string
		title?: string
		description?: string
		kind?: string
		secondary?: boolean
		path?: string
		displayPath?: string
		hint?: string | Snippet
		selected?: boolean
		page?: boolean
		card?: boolean
		muted?: boolean
		icon?: ButtonType.Icon
		leading?: Snippet
		onSelect: () => void
	}

	let {
		id,
		label,
		value = label,
		title = label,
		description,
		kind,
		secondary,
		path,
		displayPath,
		hint,
		selected,
		page,
		card,
		muted,
		icon,
		leading,
		onSelect
	}: Props = $props()
</script>

<Button
	{id}
	data-step-result={value}
	data-step-title={title}
	data-step-description={page ? undefined : description}
	aria-description={page ? description : undefined}
	data-step-kind={kind}
	data-step-secondary={secondary ? '' : undefined}
	data-step-path={path}
	data-step-display-path={displayPath}
	data-step-node={page ? 'page' : 'leaf'}
	data-highlighted={selected ? '' : undefined}
	onClick={onSelect}
	variant="subtle"
	unifiedSize={card ? 'sm' : 'md'}
	aria-label={card ? (page ? `Browse ${label} steps` : title) : undefined}
	wrapperClasses="min-w-0"
	btnClasses="h-9 px-3 justify-start duration-0 font-normal {card
		? '[&>svg]:shrink-0 focus-visible:ring-inset'
		: ''} {selected ? 'bg-surface-hover' : 'hover:bg-transparent'}"
	startIcon={icon && { ...icon, props: { size: 16, ...icon.props } }}
>
	{#if leading}
		<span class="size-4 shrink-0 center-center">{@render leading()}</span>
	{/if}
	<span
		class="min-w-0 text-left truncate"
		class:grow={!card && typeof hint !== 'function'}
		class:text-disabled={muted}>{label}</span
	>
	{#if typeof hint === 'function'}
		<span class="flex min-w-0 flex-1 items-center">{@render hint()}</span>
	{:else if hint}
		<span class="truncate max-w-[55%] text-secondary">{hint}</span>
	{/if}
	{#if page}
		<ChevronRight
			size={14}
			class="shrink-0 text-secondary {card ? '-ml-1' : ''} {card && !selected ? 'invisible' : ''}"
		/>
	{:else if !card}
		<CornerDownLeft size={14} class="shrink-0 text-secondary {selected ? '' : 'invisible'}" />
	{/if}
</Button>
