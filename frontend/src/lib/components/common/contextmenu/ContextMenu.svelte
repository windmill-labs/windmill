<script lang="ts">
	import { createContextMenu, melt } from '@melt-ui/svelte'
	import { overlayPortalTarget, overlayShown } from '$lib/components/common/overlayHost.svelte'
	import { fly } from 'svelte/transition'
	import { twMerge } from 'tailwind-merge'
	import { untrack, type Snippet } from 'svelte'
	import { pointerDownOutside } from '$lib/utils'
	import {
		getContextMenuContainerClass,
		CONTEXT_MENU_ITEM_BASE_CLASS,
		CONTEXT_MENU_ITEM_HOVER_MELT_CLASS,
		CONTEXT_MENU_ITEM_DELETE_CLASS,
		CONTEXT_MENU_ITEM_DISABLED_CLASS,
		CONTEXT_MENU_DIVIDER_CLASS,
		CONTEXT_MENU_ANIMATION_CLASSES
	} from './contextMenuStyles'

	export interface ContextMenuItem {
		id: string
		label: string
		icon?: any
		disabled?: boolean
		onClick?: () => void
		divider?: boolean
		type?: 'action' | 'delete' | 'ai'
		shortcut?: string
	}

	interface Props {
		items?: ContextMenuItem[]
		children?: Snippet
		menu?: Snippet<[{ item: ContextMenuItem }]>
		class?: string
		onItemClick?: (item: ContextMenuItem) => void
		closeOnOutsideClick?: boolean
		/** A child button already opens these actions, so the wrapper must not be a second button. */
		hasMenuButton?: boolean
		/** Tailwind z-index class of the menu; raise it above a drawer the trigger sits in. */
		zIndex?: string
	}

	let {
		items = [],
		children,
		menu,
		class: className = '',
		onItemClick,
		closeOnOutsideClick = true,
		hasMenuButton = false,
		zIndex
	}: Props = $props()

	// Overlays belong to the enclosing pane when there is one — see overlayHost.
	const hostPortal = overlayPortalTarget('body')
	const shown = overlayShown()

	const {
		elements: { menu: menuElement, item, trigger },
		states: { open },
		options: { portal: portalOption }
	} = createContextMenu({
		positioning: {
			placement: 'right-start'
		},
		preventScroll: true,
		closeOnOutsideClick: false,
		portal: untrack(() => hostPortal())
	})

	$effect(() => {
		$portalOption = hostPortal()
	})

	function handleItemClick(menuItem: ContextMenuItem) {
		if (!menuItem.disabled) {
			menuItem.onClick?.()
			onItemClick?.(menuItem)
		}
	}

	function close() {
		open.set(false)
	}

	async function getMenuElements(): Promise<HTMLElement[]> {
		return Array.from(document.querySelectorAll('[data-context-menu]')) as HTMLElement[]
	}

	function handlePointerDownOutside() {
		if (closeOnOutsideClick && open.get()) {
			close()
		}
	}
</script>

<div
	use:melt={$trigger}
	class={twMerge('block w-full h-full', className)}
	{...hasMenuButton
		? { role: 'presentation' as const }
		: { role: 'button' as const, tabindex: 0, 'aria-label': 'Right click for context menu' }}
	use:pointerDownOutside={{
		capture: true,
		stopPropagation: false,
		exclude: getMenuElements,
		onClickOutside: handlePointerDownOutside
	}}
	onpointerdown={(e) => {
		if (e.button === 0 && open.get()) {
			close()
		}
	}}
	data-context-menu-trigger
>
	{@render children?.()}
</div>

{#if $open && shown()}
	<div
		class="{getContextMenuContainerClass(zIndex)} {CONTEXT_MENU_ANIMATION_CLASSES}"
		use:melt={$menuElement}
		transition:fly={{ duration: 150, y: -10 }}
		data-context-menu
	>
		{#each items as menuItem (menuItem.id)}
			{#if menuItem.divider}
				<div class={CONTEXT_MENU_DIVIDER_CLASS}></div>
			{:else}
				<div
					class={twMerge(
						CONTEXT_MENU_ITEM_BASE_CLASS,
						menuItem.disabled
							? CONTEXT_MENU_ITEM_DISABLED_CLASS
							: menuItem.type === 'delete'
								? CONTEXT_MENU_ITEM_DELETE_CLASS
								: CONTEXT_MENU_ITEM_HOVER_MELT_CLASS,
						menuItem.type === 'ai' && !menuItem.disabled && 'text-ai'
					)}
					use:melt={$item}
					onclick={() => handleItemClick(menuItem)}
				>
					{#if menuItem.icon}
						<menuItem.icon size={14} class="mr-2 shrink-0" />
					{/if}
					{#if menu}
						{@render menu({ item: menuItem })}
					{:else}
						<span class="grow">{menuItem.label}</span>
					{/if}
					{#if menuItem.shortcut}
						<span class="ml-auto pl-4 text-2xs text-secondary shrink-0">{menuItem.shortcut}</span>
					{/if}
				</div>
			{/if}
		{/each}
	</div>
{/if}
