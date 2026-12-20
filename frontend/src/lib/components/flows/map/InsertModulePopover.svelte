<script lang="ts">
	import InsertModuleInner from './InsertModuleInner.svelte'
	import Popover from '$lib/components/meltComponents/Popover.svelte'
	import { overlayPortalTarget } from '$lib/components/common/overlayHost.svelte'

	import type { Placement } from '@floating-ui/core'

	interface Props {
		allowTrigger?: boolean
		funcDesc?: string
		kind?: 'script' | 'trigger' | 'preprocessor' | 'failure'
		placement?: Placement
		disableAi?: boolean
		trigger: import('svelte').Snippet
		triggerLabel?: string
		gutter?: number
	}

	let {
		funcDesc = $bindable(''),
		kind = 'script',
		disableAi = false,
		trigger: triggerSnippet,
		triggerLabel,
		allowTrigger = false,
		gutter = 0
	}: Props = $props()

	const portalTarget = overlayPortalTarget('#flow-editor')

	let popover: Popover

	const labels = {
		script: 'Add step',
		trigger: 'Add trigger script',
		preprocessor: 'Add preprocessor',
		failure: 'Add error handler'
	}

	export function open() {
		popover.open()
	}

	$effect(() => {
		!popover?.isOpened() && (funcDesc = '')
	})
</script>

<Popover
	bind:this={popover}
	portal={portalTarget()}
	triggerAttrs={{ 'aria-label': triggerLabel ?? labels[kind] }}
	contentClasses="p-2 max-w-lg h-[480px] bg-surface"
	class="inline-block"
	usePointerDownOutside
	floatingConfig={{
		placement: 'bottom',
		strategy: 'absolute',
		gutter,
		overflowPadding: 16,
		flip: true,
		fitViewport: true,
		overlap: false
	}}
>
	{#snippet trigger()}
		{@render triggerSnippet?.()}
	{/snippet}
	{#snippet content({ close })}
		<InsertModuleInner
			on:close={() => close()}
			on:insert
			on:new
			on:pickFlow
			on:pickScript
			{allowTrigger}
			{kind}
			{disableAi}
		/>
	{/snippet}
</Popover>
