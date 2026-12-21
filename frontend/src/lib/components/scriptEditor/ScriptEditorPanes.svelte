<script lang="ts">
	import { paneMinPercent } from '$lib/utils/splitpaneSizing'
	import type { Snippet } from 'svelte'
	import { Pane, Splitpanes } from 'svelte-splitpanes'

	interface Props {
		codePane: Snippet
		testPane: Snippet
		previewLayout?: 'right' | 'bottom'
		testPanelCollapsed?: boolean
		collapseWhenNarrow?: boolean
		preferredSize?: number
		overflowVisible?: boolean
	}

	let {
		codePane,
		testPane,
		previewLayout = 'right',
		testPanelCollapsed = false,
		collapseWhenNarrow = false,
		preferredSize = $bindable(),
		overflowVisible = false
	}: Props = $props()

	let width = $state(0)
	let height = $state(0)
	const minCodeWidth = 500
	const minTestWidth = 400
	const horizontal = $derived(previewLayout === 'bottom')
	const narrow = $derived(collapseWhenNarrow && width < minCodeWidth + minTestWidth)
	// Manual toggles last until the host changes its default or crosses the width threshold.
	let collapsed = $derived(testPanelCollapsed || narrow)
	const minimum = $derived(
		horizontal ? paneMinPercent(height, 220) : paneMinPercent(width, minTestWidth)
	)
	const testSize = $derived(collapsed ? 0 : Math.max(preferredSize ?? 30, minimum))

	export function isCollapsed() {
		return collapsed
	}

	export function toggleTestPanel() {
		collapsed = !collapsed
	}

	export function expandTestPanel() {
		collapsed = false
	}

	function measureWidth(value: number) {
		// Hidden tabs report zero and must not reset a manually opened or closed panel.
		if (value > 0) width = value
	}

	function rememberSize(size: number) {
		if (size > 0 && size < 100) preferredSize = size
	}
</script>

<div class="h-full min-h-0" bind:clientWidth={null, measureWidth} bind:clientHeight={height}>
	<Splitpanes {horizontal} class="!overflow-visible">
		<Pane size={100 - testSize} class="flex flex-col !overflow-visible">
			{@render codePane()}
		</Pane>
		<Pane
			bind:size={() => testSize, rememberSize}
			minSize={minimum}
			class={collapsed ? 'invisible' : overflowVisible ? '!overflow-visible' : ''}
		>
			{@render testPane()}
		</Pane>
	</Splitpanes>
</div>
