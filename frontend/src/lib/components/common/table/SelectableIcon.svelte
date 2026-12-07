<script lang="ts">
	import type { Snippet } from 'svelte'
	import { twMerge } from 'tailwind-merge'
	import Checkbox from '../checkbox/Checkbox.svelte'
	import type { RowSelection } from './rowSelection'

	interface Props {
		rowSelection: RowSelection
		/** The row's icon, at most 16px. */
		children: Snippet
	}

	let { rowSelection, children }: Props = $props()
</script>

<!-- The icon slot itself: the icon until the row (a `group/row`) is hovered or selection mode is
     on, the checkbox from then on. Both are stacked in a fixed 16px box and swapped with
     visibility so nothing shifts. -->
<div class="shrink-0 relative w-4 h-4">
	<div
		class={twMerge(
			'absolute inset-0',
			rowSelection.active ? 'invisible' : 'group-hover/row:invisible'
		)}
	>
		{@render children()}
	</div>
	<Checkbox
		class={twMerge(
			'absolute inset-0 w-4 h-4',
			rowSelection.active ? '' : 'invisible group-hover/row:visible'
		)}
		checked={rowSelection.selected}
		title={rowSelection.selected ? 'Deselect' : 'Select (shift-click to select a range)'}
		onClick={(e) => {
			// Left unprevented on purpose: the browser's own toggle already lands
			// on the value we are about to compute, except on a range re-select,
			// which Checkbox re-asserts. Preventing it would revert the box AFTER
			// the update and leave every clicked row visually unticked.
			e.stopPropagation()
			rowSelection.onToggle(e)
		}}
	/>
</div>
