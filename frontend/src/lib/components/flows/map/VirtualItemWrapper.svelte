<script lang="ts">
	import { NODE, type FlowNodeColorClasses } from '$lib/components/graph'
	import type { FlowModule } from '$lib/gen'
	import { classNames } from '$lib/utils'
	import { createEventDispatcher } from 'svelte'
	import { twMerge } from 'tailwind-merge'

	interface Props {
		label: string | undefined
		selectable: boolean
		id: string | undefined
		onTop?: boolean
		children?: import('svelte').Snippet<[any]>
		outputPickerVisible?: boolean
		className?: string
		previewButton?: import('svelte').Snippet
		colorClasses: FlowNodeColorClasses
		compact?: boolean
		/** Drops the shadow, for a node drawn as text on the canvas rather than as a card. */
		quiet?: boolean
	}

	let {
		label,
		selectable,
		id,
		onTop = false,
		children,
		className,
		previewButton,
		colorClasses,
		compact = false,
		quiet = false
	}: Props = $props()

	const dispatch = createEventDispatcher<{
		insert: {
			script?: { path: string; summary: string; hash: string | undefined }
			detail: 'script' | 'forloop' | 'branchone' | 'branchall' | 'trigger' | 'move'
			modules: FlowModule[]
			index: number
		}
		select: string
	}>()

	function select() {
		dispatch('select', id || label || '')
	}

	let hover: boolean = $state(false)
</script>

<div class="relative">
	<!-- svelte-ignore a11y_click_events_have_key_events -->
	<!-- svelte-ignore a11y_no_static_element_interactions -->
	<div
		class={classNames(
			'w-full max-w-full flex relative rounded-md',
			quiet ? '' : 'drop-shadow-sm',
			compact ? '' : colorClasses.bg,
			compact && selectable ? 'cursor-pointer' : '',
			onTop ? 'z-[901]' : '',
			className
		)}
		style="width: {NODE.width}px; height: {NODE.height}px;"
		onpointerdown={() => {
			if (selectable) select()
		}}
		onmouseenter={() => {
			hover = true
		}}
		onmouseleave={() => {
			hover = false
		}}
		title={selectable ? label : undefined}
		id={`flow-editor-virtual-${encodeURIComponent(id || label || '')}`}
	>
		{#if !compact}
			<div class={twMerge('absolute rounded-md inset-0', selectable ? 'cursor-pointer' : '')}>
			</div>
		{/if}
		{@render children?.({ hover, select })}
	</div>

	{@render previewButton?.()}
</div>
