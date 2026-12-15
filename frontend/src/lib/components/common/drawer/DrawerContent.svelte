<script lang="ts">
	import Tooltip from '$lib/components/Tooltip.svelte'
	import { classNames } from '$lib/utils'
	import { twMerge } from 'tailwind-merge'
	import CloseButton from '../CloseButton.svelte'
	import { triggerableByAI } from '$lib/actions/triggerableByAI.svelte'
	import { createEventDispatcher, getContext } from 'svelte'
	import EEOnly from '$lib/components/EEOnly.svelte'
	import { enterpriseLicense } from '$lib/stores'
	import { DRAWER_ANCHORED } from './Drawer.svelte'

	interface Props {
		aiId?: string | undefined
		aiDescription?: string | undefined
		title?: string | undefined
		overflow_y?: boolean
		noPadding?: boolean
		forceOverflowVisible?: boolean
		tooltip?: string
		documentationLink?: string | undefined
		CloseIcon?: any | undefined
		fullScreen?: boolean
		eeOnly?: boolean
		id?: string | undefined
		actions?: import('svelte').Snippet
		titleExtra?: import('svelte').Snippet
		/** Rendered fixed below the header, above the scrollable content. */
		banner?: import('svelte').Snippet
		/**
		 * Whether the `banner` reserves space (its baseline exists). Only then does
		 * the content hug it with tight top padding; new entities keep normal padding.
		 */
		bannerReserved?: boolean
		/** For content rendered in place of a drawer, which has nothing to close. */
		hideClose?: boolean
		/** Merged over the title's classes, e.g. to shrink it. */
		titleClass?: string
		children?: import('svelte').Snippet
	}

	let {
		aiId,
		aiDescription,
		title = undefined,
		overflow_y = true,
		noPadding = false,
		forceOverflowVisible = false,
		tooltip = '',
		documentationLink = undefined,
		CloseIcon = undefined,
		fullScreen = true,
		eeOnly = false,
		id,
		actions,
		titleExtra,
		banner,
		bannerReserved = false,
		hideClose = false,
		titleClass = undefined,
		children
	}: Props = $props()

	const dispatch = createEventDispatcher()

	// A drawer anchored to a pane (see overlayHost) is as tall as that pane, so sizing
	// against the viewport would overflow it. Asking the drawer rather than the host keeps
	// this in step with `shouldUsePortal`, which decides whether it is anchored at all.
	const drawerAnchored = getContext<(() => boolean) | undefined>(DRAWER_ANCHORED)
	const anchored = $derived(drawerAnchored?.() ?? false)
</script>

<div
	class={classNames(
		'flex flex-col divide-y',
		fullScreen && !anchored ? 'h-screen max-h-screen' : 'h-full'
	)}
	{id}
>
	<div
		class={classNames(
			'relative flex justify-between w-full items-center pr-4 py-2 gap-2',
			hideClose ? 'pl-4' : 'pl-2'
		)}
	>
		<div class="flex items-center gap-2 w-full truncate">
			{#if !hideClose}
				<div
					use:triggerableByAI={{
						id: `close-${aiId}`,
						description: `Close ${aiDescription}`,
						navigation: true,
						callback: () => {
							dispatch('close')
						}
					}}
				>
					<CloseButton on:close Icon={CloseIcon} id="{id}-close-btn" />
				</div>
			{/if}
			<span class={twMerge('font-semibold text-emphasis truncate text-lg max-w-sm', titleClass)}
				>{title ?? ''}
				{#if tooltip != '' || documentationLink}
					<Tooltip {documentationLink}>{tooltip}</Tooltip>
				{/if}</span
			>
			{#if eeOnly && !$enterpriseLicense}
				<EEOnly />
			{/if}
			{#if titleExtra}
				{@render titleExtra()}
			{/if}
		</div>
		{#if actions}
			<div class="flex gap-2 items-center justify-end shrink-0">
				{@render actions?.()}
			</div>
		{/if}
	</div>

	{#snippet contentBox(tightTop = false)}
		<div
			class={classNames(
				noPadding ? '' : tightTop ? 'px-4 pb-4 pt-1' : 'p-4',
				'grow min-h-0 max-h-full',
				forceOverflowVisible ? '!overflow-visible' : ''
			)}
			class:overflow-y-auto={overflow_y}
			style={overflow_y ? 'scrollbar-gutter: stable;' : ''}
		>
			{@render children?.()}
		</div>
	{/snippet}

	{#if banner}
		<!-- Banner + content share one `divide-y` cell: the header keeps its single
		     divider (no bordered strip around the reserved slot) and the content hugs
		     the slot with tight top padding (see `contentBox`/`bannerReserved`). -->
		<div class="flex flex-col grow min-h-0 max-h-full">
			{@render banner()}
			{@render contentBox(bannerReserved)}
		</div>
	{:else}
		{@render contentBox()}
	{/if}
</div>
