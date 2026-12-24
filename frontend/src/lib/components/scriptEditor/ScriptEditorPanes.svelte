<script lang="ts">
	import { paneMinPercent } from '$lib/utils/splitpaneSizing'
	import { tick, type Snippet } from 'svelte'
	import { Pane, Splitpanes } from 'svelte-splitpanes'

	interface Props {
		codePane: Snippet
		testPane: Snippet
		previewLayout?: 'right' | 'bottom'
		testPanelCollapsed?: boolean
		/** Where the two panels don't fit side by side, show one at a time, the code first. */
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
	let codeElement = $state<HTMLElement>()
	let testElement = $state<HTMLElement>()
	const minCodeWidth = 500
	const minTestWidth = 400
	const horizontal = $derived(previewLayout === 'bottom')
	const narrow = $derived(collapseWhenNarrow && width < minCodeWidth + minTestWidth)
	// Manual toggles last until the host changes its default or crosses the width threshold.
	let collapsed = $derived(testPanelCollapsed || narrow)
	const covering = $derived(narrow && !collapsed)
	const minimum = $derived(
		horizontal ? paneMinPercent(height, 220) : paneMinPercent(width, minTestWidth)
	)
	const testSize = $derived(collapsed ? 0 : covering ? 100 : Math.max(preferredSize ?? 30, minimum))

	export function isCollapsed() {
		return collapsed
	}

	/** Whether the Test panel is shown in place of the code. */
	export function isCovering() {
		return covering
	}

	export function toggleTestPanel() {
		setCollapsed(!collapsed)
	}

	export function expandTestPanel() {
		setCollapsed(false)
	}

	async function setCollapsed(next: boolean) {
		if (collapsed === next) return
		collapsed = next
		if (!collapseWhenNarrow) return
		await tick()
		// The host reads its shortcuts from the focused element's ancestors, so focus must not
		// stay in the panel that just disappeared.
		const [shown, hidden] = collapsed ? [codeElement, testElement] : [testElement, codeElement]
		const focused = document.activeElement
		if (focused === document.body || ((collapsed || covering) && hidden?.contains(focused))) {
			shown?.focus()
		}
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
	<Splitpanes {horizontal} class="!overflow-visible {narrow ? 'one-panel-at-a-time' : ''}">
		<Pane
			size={100 - testSize}
			class="flex flex-col {covering ? 'invisible' : '!overflow-visible'}"
		>
			<div bind:this={codeElement} tabindex="-1" class="flex flex-col h-full min-h-0 outline-none">
				{@render codePane()}
			</div>
		</Pane>
		<Pane
			bind:size={() => testSize, rememberSize}
			minSize={minimum}
			class={collapsed ? 'invisible' : overflowVisible ? '!overflow-visible' : ''}
		>
			<div bind:this={testElement} tabindex="-1" class="h-full min-h-0 outline-none">
				{@render testPane()}
			</div>
		</Pane>
	</Splitpanes>
</div>

<style>
	:global(.one-panel-at-a-time > .splitpanes__splitter) {
		display: none;
	}
</style>
