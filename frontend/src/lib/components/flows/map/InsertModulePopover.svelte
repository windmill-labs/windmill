<script lang="ts">
	import InsertModuleInner from './InsertModuleInner.svelte'
	import Popover from '$lib/components/meltComponents/Popover.svelte'
	import { overlayPortalTarget } from '$lib/components/common/overlayHost.svelte'

	import type { Placement } from '@floating-ui/core'

	interface Props {
		kind?: 'script' | 'trigger' | 'preprocessor' | 'failure'
		placement?: Placement
		disableAi?: boolean
		trigger: import('svelte').Snippet
		gutter?: number
	}

	let { kind = 'script', disableAi = false, trigger: triggerSnippet, gutter = 0 }: Props = $props()

	const portalTarget = overlayPortalTarget('#flow-editor')
	const triggerLabel = $derived(
		{
			script: 'Add step',
			preprocessor: 'Add preprocessor step',
			failure: 'Add error handler',
			trigger: 'Add trigger'
		}[kind]
	)
</script>

<Popover
	portal={portalTarget()}
	contentClasses="p-2 max-w-lg h-[480px] has-[[data-step-home]]:h-auto flex flex-col bg-surface"
	class="inline-block"
	usePointerDownOutside
	triggerAttrs={{ 'aria-label': triggerLabel }}
	floatingConfig={{
		placement: 'bottom',
		strategy: 'absolute',
		gutter,
		overflowPadding: 16,
		flip: false,
		fitViewport: true,
		overlap: true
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
			on:new={close}
			on:pickFlow
			on:pickFlow={close}
			on:pickScript
			on:pickScript={close}
			{kind}
			{disableAi}
		/>
	{/snippet}
</Popover>
