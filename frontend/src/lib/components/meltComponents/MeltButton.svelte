<script lang="ts">
	import { type AnyMeltElement } from '@melt-ui/svelte'
	import { conditionalMelt } from '$lib/utils'
	import { triggerableByAI } from '$lib/actions/triggerableByAI.svelte'

	interface Props {
		aiId?: string | undefined
		aiDescription?: string | undefined
		/** The click only opens a menu, a drawer or a page for the user: the chat triggers it
		 * without a confirmation card. */
		aiNavigation?: boolean
		meltElement?: AnyMeltElement | undefined
		type?: 'button' | 'submit' | 'reset' | null | undefined
		title?: string
		id?: string | undefined
		class?: string
		children?: import('svelte').Snippet
		onClick?: (event: MouseEvent) => void
	}

	let {
		aiId = undefined,
		aiDescription = undefined,
		aiNavigation = undefined,
		meltElement = undefined,
		type = undefined,
		title = '',
		id = undefined,
		class: className = '',
		children,
		onClick
	}: Props = $props()

	let buttonRef: HTMLButtonElement | undefined = $state(undefined)
</script>

<button
	bind:this={buttonRef}
	use:conditionalMelt={meltElement}
	use:triggerableByAI={{
		id: aiId,
		description: aiDescription,
		navigation: aiNavigation,
		callback: () => {
			buttonRef?.click()
		}
	}}
	class={className}
	{type}
	{title}
	{id}
	{...$meltElement}
	onclick={onClick}
>
	{@render children?.()}
</button>
