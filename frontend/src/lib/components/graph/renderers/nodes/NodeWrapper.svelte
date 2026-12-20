<script lang="ts">
	import DarkModeObserver from '$lib/components/DarkModeObserver.svelte'
	import { Handle, Position } from '@xyflow/svelte'
	import { twMerge } from 'tailwind-merge'
	import ContextMenu, { type ContextMenuItem } from '../../../common/contextmenu/ContextMenu.svelte'
	import { contextMenuItemsFromMenu } from '../../../common/contextmenu/fromMenuItems'
	import { getGraphContext } from '../../graphContext'
	import type { Item } from '$lib/utils'

	interface Props {
		enableSourceHandle?: boolean
		enableTargetHandle?: boolean
		wrapperClass?: string
		contextMenuItems?: ContextMenuItem[]
		menuItems?: Item[]
		/** xyflow node ID — used to fade nodes that are part of a moving subflow */
		nodeId?: string
		children?: import('svelte').Snippet<[any]>
	}

	let {
		enableSourceHandle = true,
		enableTargetHandle = true,
		wrapperClass = '',
		contextMenuItems = undefined,
		menuItems = undefined,
		nodeId = undefined,
		children
	}: Props = $props()

	let resolvedContextMenuItems: ContextMenuItem[] | undefined = $derived(
		contextMenuItems ?? (menuItems && contextMenuItemsFromMenu(menuItems))
	)

	// NodeWrapper is reused outside the flow graph (e.g. the app decision-tree
	// editor) where FlowGraphContext is never set, so guard against undefined.
	const { moveManager } = getGraphContext() ?? {}

	let faded = $derived(nodeId != null && (moveManager?.draggedNodeIds?.has(nodeId) ?? false))

	let darkMode: boolean = $state(false)
</script>

<DarkModeObserver bind:darkMode />

{#if resolvedContextMenuItems && resolvedContextMenuItems.length > 0}
	<ContextMenu items={resolvedContextMenuItems} hasMenuButton={!!menuItems?.length}>
		<div class={twMerge('relative rounded-md', faded ? 'opacity-30' : '', wrapperClass)}>
			{@render children?.({ darkMode })}
		</div>

		{@render handles()}
	</ContextMenu>
{:else}
	<div class={twMerge('relative rounded-md', faded ? 'opacity-30' : '', wrapperClass)}>
		{@render children?.({ darkMode })}
	</div>

	{@render handles()}
{/if}

{#snippet handles()}
	{#if enableSourceHandle}
		<Handle type="source" isConnectable={false} position={Position.Bottom} aria-hidden="true" />
	{/if}

	{#if enableTargetHandle}
		<Handle type="target" isConnectable={false} position={Position.Top} aria-hidden="true" />
	{/if}
{/snippet}
