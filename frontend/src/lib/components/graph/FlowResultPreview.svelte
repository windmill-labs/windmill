<script lang="ts">
	import { Hash, List, ToggleLeft, Type } from 'lucide-svelte'
	import type { ResultPreview } from './flowEndpointLabel'

	let {
		preview,
		scope = 'step',
		label = true
	}: {
		preview: ResultPreview
		scope?: 'step' | 'flow'
		/** Names the line "Step result" or "Flow result". Without it the line is a caption under
		 * the step, in a smaller size. */
		label?: boolean
	} = $props()
	const fields = $derived(
		typeof preview === 'object' && preview.kind === 'object' ? preview.fields : undefined
	)
	const grid = $derived(scope === 'step' && fields && fields.length > 2)
	const iconSize = $derived(label ? 16 : 12)
	const SCALARS = {
		text: { icon: Type, text: 'Text' },
		number: { icon: Hash, text: 'Number' },
		boolean: { icon: ToggleLeft, text: 'True or false' }
	}
</script>

{#snippet shape()}
	{#if typeof preview === 'string'}
		<span class="truncate text-primary">{preview}</span>
	{:else if preview.kind === 'scalar'}
		{#if preview.type === 'nothing'}
			<span class="truncate text-hint">Nothing returned</span>
		{:else}
			{@const scalar = SCALARS[preview.type]}
			<scalar.icon size={iconSize} class="shrink-0" />
			<span class="truncate">{scalar.text}</span>
		{/if}
	{:else if preview.kind === 'table'}
		{@const columns = Math.min(4, preview.columns)}
		{@const rows = Math.min(3, preview.rows)}
		<svg
			aria-hidden="true"
			class="shrink-0 text-secondary"
			width={(iconSize * 3) / 2}
			height={iconSize}
			viewBox="0 0 24 16"
			fill="none"
			stroke="currentColor"
		>
			<rect x="1.5" y="1.5" width="21" height="13" rx="2" opacity=".7" />
			<path d="M2 3.5h20" stroke-width="3" opacity=".45" />
			{#each Array(columns - 1) as _, i (i)}
				{@const x = 1.5 + (21 * (i + 1)) / columns}
				<path d={`M${x} 1.5V14.5`} opacity=".55" />
			{/each}
			{#each Array(rows) as _, i (i)}
				<path d={`M2 ${5 + (9 * i) / rows}h20`} opacity=".55" />
			{/each}
		</svg>
		<!-- As a caption, the columns would not fit beside the edge under the step. -->
		<span class="min-w-0 truncate">
			<span class="sr-only">Table, </span>{preview.rows}
			{preview.rows === 1 ? 'row' : 'rows'}{#if label}
				· {preview.columns}
				{preview.columns === 1 ? 'column' : 'columns'}{/if}
		</span>
	{:else if preview.kind === 'list'}
		<List size={iconSize} class="shrink-0 text-secondary" />
		<span class="truncate">{preview.count} {preview.count === 1 ? 'item' : 'items'}</span>
	{:else if fields && (scope === 'step' || fields.length <= 2)}
		<span class={grid ? 'grid min-w-0 grow grid-cols-2 gap-x-2' : 'min-w-0 truncate'}>
			{#each fields as [key, value], i (key)}
				<span class="inline-block max-w-full truncate align-top">
					{#if i > 0 && !grid}<span class="mx-1 text-secondary">·</span>{/if}{key}
					<span class="text-emphasis">{value}</span>
				</span>
			{/each}
		</span>
	{:else}
		<svg
			aria-hidden="true"
			width={(iconSize * 3) / 2}
			height={iconSize}
			class="shrink-0 text-secondary"
			viewBox="0 0 24 16"
			fill="currentColor"
		>
			{#each Array(Math.min(3, preview.count)) as _, i (i)}
				<rect x="1" y={2 + i * 5} width="7" height="2.5" rx="1" opacity=".8" />
				<rect x="11" y={2 + i * 5} width="12" height="2.5" rx="1" opacity=".35" />
			{/each}
		</svg>
		<span class="min-w-0 truncate">
			<span class="sr-only">Object, </span>{preview.count}
			{preview.count === 1 ? 'field' : 'fields'}
		</span>
	{/if}
{/snippet}

<span
	class="flex min-w-0 gap-1 text-left {label
		? 'text-xs leading-4'
		: 'text-2xs leading-4'} {scope === 'step' ? 'w-full gap-2 items-start' : 'flex-col'}"
>
	{#if !label}
		<span class="sr-only">{scope === 'step' ? 'Step result:' : 'Flow result:'}</span>
	{:else if scope === 'step'}
		<span class="shrink-0 font-normal text-secondary">Step result</span>
	{:else}
		<span class="font-medium text-emphasis">Flow result</span>
	{/if}
	<span class="flex min-w-0 grow items-center gap-1.5 font-normal tabular-nums text-secondary">
		{@render shape()}
	</span>
</span>
