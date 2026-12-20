<script lang="ts">
	import { getFlowTestSession } from '../testing/flowTestSession.svelte'
	import { expressionView } from '../expressionView.svelte'
	import DropdownV2 from '$lib/components/DropdownV2.svelte'
	import type { Item } from '$lib/utils'
	import { PanelRight } from 'lucide-svelte'
	import { getContext } from 'svelte'
	import type { Placement } from '@floating-ui/core'
	import type { FlowPanelDetachContext } from '../types'

	interface Props {
		/** 'control' borrows the graph control bar's cell styling; 'header' matches the icon
		 *  buttons beside it in the panel's card header. */
		variant: 'control' | 'header'
		placement?: Placement
		graphItems?: Item[]
	}

	let { variant, placement = 'bottom-end', graphItems = [] }: Props = $props()

	const panelDetach = getContext<FlowPanelDetachContext | undefined>('flowPanelDetach')
	const editor = !!getFlowTestSession()

	// Named options with a check, no per-row icons: whether the panel is attached is plain
	// from the layout, so the only thing worth spelling out is which of the three is active —
	// and Auto is the one name that doesn't say what it follows.
	const PANEL_PREFERENCES = [
		{
			value: 'auto' as const,
			displayName: 'Auto',
			tooltip: editor
				? 'Show the graph and details together when they fit'
				: 'Follows the editor width: attached when there is room, detached when not'
		},
		{ value: 'docked' as const, displayName: editor ? 'Side by side' : 'Attached' },
		{ value: 'modal' as const, displayName: editor ? 'One at a time' : 'Detached' }
	]

	const items = $derived.by(() => {
		const layout = panelDetach?.enabled()
			? PANEL_PREFERENCES.map((p, index) => ({
					sectionTitle: index === 0 && editor ? 'Editor layout' : undefined,
					displayName: p.displayName,
					tooltip: p.tooltip,
					selected: panelDetach?.preference() === p.value,
					action: () => panelDetach?.setPreference(p.value)
				}))
			: []
		const expressions = editor
			? (['guided', 'javascript'] as const).map((value, index) => ({
					sectionTitle: index === 0 ? 'Expressions' : undefined,
					displayName: value === 'guided' ? 'Guided' : 'JavaScript',
					tooltip:
						value === 'guided'
							? 'Show conditions and step sources as fields when they fit'
							: 'Show conditions and step sources as code',
					selected: expressionView.val === value,
					action: () => (expressionView.val = value)
				}))
			: []
		return [
			...layout,
			...expressions,
			...graphItems
				.filter((item) => !item.hide)
				.map((item, index) => ({
					...item,
					sectionTitle: index === 0 ? 'Show on graph' : undefined
				}))
		]
	})
</script>

{#if items.length}
	<DropdownV2
		{items}
		{placement}
		customWidth={224}
		triggerLabel={editor ? 'View options' : 'Where the step panel opens'}
		class={variant === 'control'
			? 'svelte-flow__controls-button !justify-center'
			: 'size-7 shrink-0 rounded-md hover:bg-surface-hover'}
	>
		{#snippet buttonReplacement()}
			<PanelRight size="14" />
		{/snippet}
	</DropdownV2>
{/if}
