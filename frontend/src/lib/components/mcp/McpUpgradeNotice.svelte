<script lang="ts">
	import { resource } from 'runed'
	import { UserService, type TruncatedToken } from '$lib/gen'
	import { Alert, Button } from '$lib/components/common'
	import { sendUserToast } from '$lib/toast'
	import { displayDate } from '$lib/utils'
	import { MCP_SESSION } from './McpAccessPicker.svelte'
	import { upgradableMcpTokens } from './mcpUpgrade'

	let upgrading = $state<string | undefined>(undefined)

	// All of them rather than a first page: the tokens looked for are among the oldest.
	const tokens = resource(
		() => undefined,
		async () =>
			upgradableMcpTokens(await UserService.listTokens({ excludeEphemeral: true, perPage: 10000 }))
	)

	function name(token: TruncatedToken): string {
		if (token.label?.startsWith('mcp-oauth-')) return 'OAuth sign-in'
		return token.label || 'Unnamed token'
	}

	async function upgrade(token: TruncatedToken) {
		upgrading = token.token_prefix
		try {
			await UserService.updateTokenScopes({
				tokenPrefix: token.token_prefix,
				requestBody: { scopes: [...(token.scopes ?? []), MCP_SESSION] }
			})
			sendUserToast('Connection upgraded. Reconnect your AI client to load the new tools.')
			await tokens.refetch()
		} catch (err) {
			sendUserToast(`Failed to upgrade connection: ${err.body ?? err.message}`, true)
		} finally {
			upgrading = undefined
		}
	}
</script>

{#if tokens.current?.length}
	<Alert type="info" size="xs" title="Upgrade your MCP connections">
		<div class="flex flex-col gap-2">
			<span>These connections may use the older tools. After an upgrade:</span>
			<ul class="list-disc pl-4">
				<li>Writes become drafts until they are deployed.</li>
				<li>Variable values are no longer readable.</li>
				<li>
					Scripts and flows run with <code>run_script</code> and <code>run_flow</code>, not one tool
					each.
				</li>
				<li>The older tools cannot be restored from this page.</li>
			</ul>
			<ul class="flex flex-col gap-1">
				{#each tokens.current as token (token.token_prefix)}
					<li class="flex items-center justify-between gap-2">
						<span class="min-w-0 truncate">
							<span class="font-semibold">{name(token)}</span>
							<span class="font-mono">{token.token_prefix}****</span>, last used
							{displayDate(token.last_used_at)}
						</span>
						<Button
							unifiedSize="xs"
							variant="default"
							loading={upgrading === token.token_prefix}
							disabled={upgrading !== undefined}
							onClick={() => upgrade(token)}
						>
							Upgrade
						</Button>
					</li>
				{/each}
			</ul>
		</div>
	</Alert>
{/if}
