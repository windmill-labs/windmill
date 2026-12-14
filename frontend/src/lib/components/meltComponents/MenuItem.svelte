<script lang="ts">
	import { melt } from '@melt-ui/svelte'
	import type { MenubarMenuElements } from '@melt-ui/svelte'
	import { triggerableByAI } from '$lib/actions/triggerableByAI.svelte'
	import { onCustomEvent } from '$lib/svelte5Utils.svelte'

	interface Props {
		/** The menu stays open after a click on this item, for a setting whose effect shows in it. */
		keepOpen?: boolean
		aiId?: string | undefined
		aiDescription?: string | undefined
		href?: string | undefined
		disabled?: boolean
		target?: string | undefined
		item: MenubarMenuElements['item']
		class?: string | undefined
		lightMode?: boolean
		onClick?: (event: MouseEvent) => void
		children?: import('svelte').Snippet
		onFocusIn?: (event: FocusEvent) => void
		onFocusOut?: (event: FocusEvent) => void
	}

	let {
		keepOpen = false,
		aiId = undefined,
		aiDescription = undefined,
		href = undefined,
		disabled = false,
		target = undefined,
		item,
		class: classNames = undefined,
		lightMode = false,
		children,
		onClick,
		onFocusIn,
		onFocusOut
	}: Props = $props()

	let aRef: HTMLAnchorElement | undefined = $state(undefined)
	let buttonRef: HTMLButtonElement | undefined = $state(undefined)
</script>

{#if href}
	<a
		bind:this={aRef}
		use:melt={$item}
		use:triggerableByAI={{
			id: aiId,
			description: aiDescription,
			navigation: !!href,
			callback: () => {
				aRef?.click()
			}
		}}
		{href}
		class={classNames}
		data-light-mode={lightMode}
		role="menuitem"
		aria-disabled={disabled}
		tabindex={disabled ? -1 : undefined}
		{target}
		onfocusin={onFocusIn}
		onfocusout={onFocusOut}
		onclick={onClick}
	>
		{@render children?.()}
	</a>
{:else}
	<button
		bind:this={buttonRef}
		onclick={onClick}
		use:melt={$item}
		use:onCustomEvent={{
			event: 'm-click',
			// Cancelling melt's own click event skips its close; the click itself still runs.
			handler: (e: Event) => {
				if (keepOpen) e.preventDefault()
			}
		}}
		use:triggerableByAI={{
			id: aiId,
			description: aiDescription,
			callback: () => {
				buttonRef?.click()
			}
		}}
		{disabled}
		class={classNames}
		role="menuitem"
		data-light-mode={lightMode}
		onfocusin={onFocusIn}
		onfocusout={onFocusOut}
	>
		{@render children?.()}
	</button>
{/if}
