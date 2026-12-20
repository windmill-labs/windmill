<script lang="ts">
	import type { FlowModuleValue } from '$lib/gen'
	import FlowCardHeader from './FlowCardHeader.svelte'

	interface Props {
		title?: string | undefined
		editableTitle?: boolean
		summary?: string | undefined
		description?: string | undefined
		subtitle?: string | undefined
		subtitleDocLink?: string | undefined
		/** In place of `subtitle`, for one that is not plain text. */
		subtitleContent?: import('svelte').Snippet
		noEditor: boolean
		noHeader?: boolean
		flowModuleValue?: FlowModuleValue | undefined
		header?: import('svelte').Snippet
		linkedPreview?: import('svelte').Snippet
		action?: import('svelte').Snippet
		children?: import('svelte').Snippet
		isAgentTool?: boolean
		siblingToolNames?: string[]
	}

	let {
		title = undefined,
		editableTitle = false,
		summary = $bindable(undefined),
		description = $bindable(undefined),
		subtitle = undefined,
		subtitleDocLink = undefined,
		subtitleContent,
		noEditor,
		noHeader = false,
		flowModuleValue = undefined,
		header,
		linkedPreview,
		action,
		children,
		isAgentTool = false,
		siblingToolNames = undefined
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
				{editableTitle}
				bind:summary
				bind:description
				{subtitle}
				{subtitleDocLink}
				{subtitleContent}
				{flowModuleValue}
				{linkedPreview}
				{action}
				{isAgentTool}
				{siblingToolNames}
			>
				{@render header?.()}
			</FlowCardHeader>
		</div>
	{/if}

	<div class="min-h-0 flex-grow">
		{@render children?.()}
	</div>
</div>
