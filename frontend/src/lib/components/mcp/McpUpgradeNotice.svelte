<script lang="ts">
	import { resource } from 'runed'
	import { SvelteSet } from 'svelte/reactivity'
	import { UserService, type TruncatedToken } from '$lib/gen'
	import { Alert } from '$lib/components/common'
	import Checkbox from '$lib/components/common/checkbox/Checkbox.svelte'
	import ConfirmationModal from '$lib/components/common/confirmationModal/ConfirmationModal.svelte'
	import { sendUserToast } from '$lib/toast'
	import { displayDate, pluralize } from '$lib/utils'
	import { MCP_SESSION } from './McpAccessPicker.svelte'
	import { upgradableMcpTokens } from './mcpUpgrade'

	let open = $state(false)
	let upgrading = $state(false)
	const unchecked = new SvelteSet<string>()

	// All of them rather than a first page: the tokens looked for are among the oldest.
	const tokens = resource(
		() => undefined,
		async () =>
			upgradableMcpTokens(await UserService.listTokens({ excludeEphemeral: true, perPage: 10000 }))
	)
	const listed = $derived(tokens.current ?? [])
	const selected = $derived(listed.filter((t) => !unchecked.has(t.token_prefix)))

	function name(token: TruncatedToken): string {
		if (token.label?.startsWith('mcp-oauth-')) return 'OAuth sign-in'
		return token.label || 'Unnamed token'
	}

	function review() {
		unchecked.clear()
		open = true
	}

	// From our own state: `Checkbox` is back to its old value by the time `change` fires.
	function toggle(prefix: string) {
		if (!unchecked.delete(prefix)) unchecked.add(prefix)
	}

	async function upgrade() {
		upgrading = true
		const failures: string[] = []
		const picked = selected
		for (const token of picked) {
			try {
				await UserService.updateTokenScopes({
					tokenPrefix: token.token_prefix,
					requestBody: { scopes: [...(token.scopes ?? []), MCP_SESSION] }
				})
			} catch (err) {
				failures.push(`${name(token)} (${token.token_prefix}****): ${err.body ?? err.message}`)
			}
		}
		const upgraded = picked.length - failures.length
		if (upgraded > 0) {
			sendUserToast(
				`${pluralize(upgraded, 'connection')} upgraded. Reconnect your AI client to load the new tools.`
			)
		}
		if (failures.length > 0) {
			sendUserToast(`Failed to upgrade ${failures.join(', ')}`, true)
		}
		await tokens.refetch()
		upgrading = false
		// On a failure too: the dialog would dim the toasts. What failed is still listed on reopening.
		open = false
	}
</script>

{#if listed.length > 0}
	<Alert
		type="info"
		size="xs"
		title="An improved MCP toolset is available for {listed.length === 1
			? 'one'
			: listed.length} of your connections"
		actions={[{ label: 'Review and upgrade', onClick: review }]}
	/>

	<!-- Portalled out of the drawer the notice sits in, which would confine the dialog. -->
	<ConfirmationModal
		{open}
		alwaysPortal
		type="info"
		showIcon={false}
		title="Upgrade to the improved MCP toolset"
		confirmationText="Upgrade {pluralize(selected.length, 'connection')}"
		confirmDisabled={selected.length === 0}
		loading={upgrading}
		onConfirmed={upgrade}
		onCanceled={() => (open = false)}
	>
		<div class="flex flex-col gap-3 text-xs">
			<p>
				We rebuilt the MCP toolset for building on Windmill. Your AI client gets the same tools as
				Windmill's AI sessions, to build apps, flows, triggers, data tables and AI agents.
			</p>
			<ul class="flex max-h-60 flex-col gap-2 overflow-y-auto p-1 -m-1">
				{#each listed as token (token.token_prefix)}
					<li>
						<label class="flex items-center gap-2">
							<Checkbox
								class="shrink-0"
								checked={!unchecked.has(token.token_prefix)}
								disabled={upgrading}
								onChange={() => toggle(token.token_prefix)}
							/>
							<span class="min-w-0 truncate">
								<span class="font-semibold text-emphasis">{name(token)}</span>
								<span class="font-mono">{token.token_prefix}****</span>, last used
								{displayDate(token.last_used_at)}
							</span>
						</label>
					</li>
				{/each}
			</ul>
			<p class="text-2xs text-hint">This cannot be undone from this page.</p>
		</div>
	</ConfirmationModal>
{/if}
