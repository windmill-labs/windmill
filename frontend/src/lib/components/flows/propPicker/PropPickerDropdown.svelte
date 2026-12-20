<script lang="ts">
	import Popover from '$lib/components/meltComponents/Popover.svelte'
	import type { Snippet } from 'svelte'

	interface Props {
		/** The wrapper's picker, with its deliver logic. */
		body: Snippet
		/** Escape or a click outside: the row disarms its connect, which unmounts this. */
		onClose: () => void
		/** Move the focus to the body's first input on open. Off: the field keeps it. */
		focusSearch?: boolean
		/** Opened from the field, which arms no connect: nothing else closes it on a click away. */
		closeOnOutsideClick?: boolean
		/** The field it belongs to, whose clicks are not outside. */
		ownField?: string
	}

	let {
		body,
		onClose,
		focusSearch = false,
		closeOnOutsideClick = false,
		ownField
	}: Props = $props()

	let inputWidth = $state(0)
	let contentEl: HTMLElement | undefined = $state(undefined)
</script>

<!-- Mounted only while its input is armed, and open from the start. The trigger is an invisible
     strip under the input: melt anchors on its trigger, and this puts the dropdown under the field
     rather than under the plug button, which sits in the header above it. -->
<div class="absolute inset-x-0 top-full h-0" bind:clientWidth={inputWidth}>
	<Popover
		isOpen={true}
		placement="bottom-start"
		floatingConfig={{
			placement: 'bottom-start',
			strategy: 'absolute',
			gutter: 0,
			overflowPadding: 8,
			flip: false,
			fitViewport: true
		}}
		disableFocusTrap
		openFocus={() => (focusSearch ? (contentEl?.querySelector('input') ?? null) : null)}
		closeFocus={null}
		usePointerDownOutside
		{closeOnOutsideClick}
		excludeSelectors={['[data-prop-picker]', '[data-plug-connect]', ownField]
			.filter(Boolean)
			.join(', ')}
		extraProps={{ 'data-prop-picker': true }}
		contentClasses="flex flex-col overflow-hidden bg-surface border"
		contentStyle="width: {Math.max(inputWidth, 320)}px;"
		class="block w-full h-0 p-0 border-0"
		triggerAttrs={{ tabindex: -1, 'aria-hidden': true }}
		{onClose}
	>
		{#snippet content()}
			<!-- Shrinks to the room left below the field: it never flips over the field. -->
			<div bind:this={contentEl} class="flex flex-col max-h-[360px] min-h-0 shrink">
				{@render body()}
			</div>
		{/snippet}
	</Popover>
</div>
