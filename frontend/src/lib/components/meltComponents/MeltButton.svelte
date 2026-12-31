<script lang="ts">
	import { type AnyMeltElement } from '@melt-ui/svelte'
	import { conditionalMelt } from '$lib/utils'

	interface Props {
		meltElement?: AnyMeltElement | undefined
		type?: 'button' | 'submit' | 'reset' | null | undefined
		title?: string
		id?: string | undefined
		class?: string
		children?: import('svelte').Snippet
		onClick?: (event: MouseEvent) => void
	}

	let {
		meltElement = undefined,
		type = undefined,
		title = '',
		id = undefined,
		class: className = '',
		children,
		onClick
	}: Props = $props()
</script>

<button
	use:conditionalMelt={meltElement}
	class={className}
	{type}
	{title}
	{id}
	{...$meltElement}
	onclick={onClick}
>
	{@render children?.()}
</button>
