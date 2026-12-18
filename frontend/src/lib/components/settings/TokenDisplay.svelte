<script lang="ts">
	import { X } from 'lucide-svelte'
	import { Button } from '$lib/components/common'
	import Alert from '../common/alert/Alert.svelte'
	import ClipboardPanel from '../details/ClipboardPanel.svelte'

	interface Props {
		token: string
		mcpUrl?: string
		/** Also show the raw bearer token alongside `mcpUrl` for clients that send an
		 *  `Authorization: Bearer` header instead of a query param. */
		showBearer?: boolean
		/** The same token on one workspace's own URL. */
		workspaceMcpUrl?: string
		workspace?: string
		title?: string
		onClose?: () => void
	}

	let {
		token,
		mcpUrl,
		showBearer = false,
		workspaceMcpUrl,
		workspace,
		title,
		onClose
	}: Props = $props()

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
	{#if showBearer}
		<div class="flex flex-col gap-1">
			<span class="text-xs font-semibold text-emphasis">Bearer token</span>
			<ClipboardPanel content={token} size="sm" />
			<p class="text-2xs text-secondary">
				Pass as <code>Authorization: Bearer &lt;token&gt;</code> with the endpoint URL above.
			</p>
		</div>
		{#if mcpUrl}
			<div class="flex flex-col gap-1">
				<span class="text-xs font-semibold text-emphasis">URL with token</span>
				<ClipboardPanel content={mcpUrl} size="sm" />
				<p class="text-2xs text-secondary">
					For clients that only accept a single URL without custom headers.
				</p>
			</div>
		{/if}
	{:else}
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
	{/if}
	<Alert type="warning" size="xs" title="Copy it now">
		{mcpUrl && !showBearer ? 'The URL holds' : 'This holds'} the token, and it is not shown again.
	</Alert>
</div>
