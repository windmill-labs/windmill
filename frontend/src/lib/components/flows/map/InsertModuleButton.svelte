<script lang="ts">
	import type { IconType } from '$lib/utils'
	import { Plus } from 'lucide-svelte'
	import { getGraphContext } from '$lib/components/graph/graphContext'

	type Props = {
		Icon?: IconType
		title?: string
		id?: string
		showLabel?: boolean
		/** Drawn as a dot on the edge until the pointer or the focus reaches the element marked
		 *  `group/insert` around it, or the menu it opens is open. */
		quiet?: boolean
	}

	let { Icon = Plus, title, id, showLabel = false, quiet = false }: Props = $props()
	const graph = getGraphContext()
</script>

<span class="center-center p-2 group relative">
	{#if quiet}
		<span
			aria-hidden="true"
			class="absolute size-1.5 rounded-full bg-[var(--xy-edge-stroke,var(--xy-edge-stroke-default))] transition-opacity duration-150 group-hover/insert:opacity-0 group-focus-within/insert:opacity-0 group-has-[[aria-expanded=true]]/insert:opacity-0 [@media(hover:none)]:opacity-0"
		></span>
	{/if}
	<span
		{title}
		{id}
		class={[
			'flex items-center justify-center border border-border-normal transition',
			// The edge runs behind these: a translucent hover would let it show through.
			showLabel
				? 'rounded-md h-8 w-max gap-2 px-3 bg-surface text-xs font-medium text-emphasis group-hover:bg-surface-secondary'
				: graph?.compactNodes
					? // Filled and ringed with the canvas colour: the edge stops short of the circle.
						`rounded-full bg-surface-secondary text-primary ring-4 ring-surface-secondary group-hover:text-emphasis ${graph.branchWidth ? 'size-6' : 'size-5'}`
					: 'rounded-md size-5 bg-surface-secondary text-primary group-hover:bg-surface-hover',
			quiet &&
				'scale-50 opacity-0 duration-150 group-hover/insert:scale-100 group-hover/insert:opacity-100 group-focus-within/insert:scale-100 group-focus-within/insert:opacity-100 group-has-[[aria-expanded=true]]/insert:scale-100 group-has-[[aria-expanded=true]]/insert:opacity-100 [@media(hover:none)]:scale-100 [@media(hover:none)]:opacity-100'
		]}
	>
		<Icon size={graph?.branchWidth ? 16 : showLabel ? 16 : 12} />
		{#if showLabel}{title}{/if}
	</span>
</span>
