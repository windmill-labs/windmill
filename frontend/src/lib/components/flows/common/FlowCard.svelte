<script lang="ts">
	import type { FlowModuleValue } from '$lib/gen'
	import FlowCardHeader from './FlowCardHeader.svelte'

	interface Props {
		title?: string | undefined
		summary?: string | undefined
		description?: string | undefined
		subtitle?: string | undefined
		subtitleDocLink?: string | undefined
		noEditor: boolean
		noHeader?: boolean
		flowModuleValue?: FlowModuleValue | undefined
		header?: import('svelte').Snippet
		action?: import('svelte').Snippet
		children?: import('svelte').Snippet
		isAgentTool?: boolean
		siblingToolNames?: string[]
		/** Test runs of this script step use the user's own draft. */
		usesDraft?: boolean
	}

	let {
		title = undefined,
		summary = $bindable(undefined),
		description = $bindable(undefined),
		subtitle = undefined,
		subtitleDocLink = undefined,
		noEditor,
		noHeader = false,
		flowModuleValue = undefined,
		header,
		action,
		children,
		isAgentTool = false,
		siblingToolNames = undefined,
		usesDraft = false
	}: Props = $props()
</script>

<div class="flex flex-col h-full">
	{#if !noEditor && !noHeader}
		<div>
			<FlowCardHeader
				on:setHash
				on:reload
				on:fork
				{title}
				bind:summary
				bind:description
				{subtitle}
				{subtitleDocLink}
				{flowModuleValue}
				{action}
				{isAgentTool}
				{siblingToolNames}
				{usesDraft}
			>
				{@render header?.()}
			</FlowCardHeader>
		</div>
	{/if}

	<div class="min-h-0 flex-grow">
		{@render children?.()}
	</div>
</div>
