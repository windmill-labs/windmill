<script lang="ts">
	import { X } from 'lucide-svelte'
	import { Button } from '$lib/components/common'
	import Alert from '../common/alert/Alert.svelte'
	import ClipboardPanel from '../details/ClipboardPanel.svelte'

	interface Props {
		token: string
		mcpUrl?: string
		/** The same token on one workspace's own URL. */
		workspaceMcpUrl?: string
		workspace?: string
		title?: string
		onClose?: () => void
	}

	let { token, mcpUrl, workspaceMcpUrl, workspace, title, onClose }: Props = $props()

	const displayTitle = $derived(title || (mcpUrl ? 'MCP URL generated' : 'Token created'))
</script>

<div class="mb-6 flex flex-col gap-3 rounded-md border bg-surface-tertiary p-4">
	<div class="flex items-center justify-between gap-2">
		<span class="text-sm font-semibold text-emphasis">{displayTitle}</span>
		{#if onClose}
			<Button
				variant="subtle"
				unifiedSize="xs"
				iconOnly
				startIcon={{ icon: X }}
				aria-label="Close"
				title="Close"
				onClick={onClose}
			/>
		{/if}
	</div>
	<div class="flex flex-col gap-1">
		{#if workspaceMcpUrl}
			<span class="text-xs font-semibold text-emphasis">Global MCP URL</span>
		{/if}
		<ClipboardPanel content={mcpUrl ?? token} size="sm" />
		{#if mcpUrl}
			<p class="text-2xs text-secondary">Add it to your AI client as a remote MCP server.</p>
		{/if}
	</div>
	{#if workspaceMcpUrl}
		<div class="flex flex-col gap-1">
			<span class="text-xs font-semibold text-emphasis">{workspace} MCP URL</span>
			<ClipboardPanel content={workspaceMcpUrl} size="sm" />
		</div>
	{/if}
	<Alert type="warning" size="xs" title="Copy it now">
		{mcpUrl ? 'The URL holds' : 'This is'} the token, and it is not shown again.
	</Alert>
</div>
