<script lang="ts">
	import Modal2 from '$lib/components/common/modal/Modal2.svelte'
	import { Alert, Button } from '$lib/components/common'
	import ClipboardPanel from '$lib/components/details/ClipboardPanel.svelte'
	import TokenDisplay from '$lib/components/settings/TokenDisplay.svelte'
	import { UserService } from '$lib/gen'
	import { mcpTokenUrlDisabled } from '$lib/mcpAuth'
	import { KeyRound } from 'lucide-svelte'
	import { toolsetMcpUrl } from './mcpToolsetApi'

	interface Props {
		workspace: string
	}

	let { workspace }: Props = $props()

	let isOpen = $state(false)
	let toolsetPath = $state('')
	let justCreated = $state(false)

	let creatingToken = $state(false)
	let tokenError = $state('')
	let generatedToken = $state('')
	let generatedTokenUrl = $state('')

	const endpointUrl = $derived(toolsetPath ? toolsetMcpUrl(workspace, toolsetPath) : '')

	function resetTokenState() {
		creatingToken = false
		tokenError = ''
		generatedToken = ''
		generatedTokenUrl = ''
	}

	export function open(path: string, opts?: { justCreated?: boolean }) {
		toolsetPath = path
		justCreated = Boolean(opts?.justCreated)
		resetTokenState()
		isOpen = true
	}

	$effect(() => {
		if (!isOpen) {
			resetTokenState()
		}
	})

	async function handleCreateTokenUrl() {
		if (!toolsetPath) return
		creatingToken = true
		tokenError = ''
		generatedToken = ''
		generatedTokenUrl = ''
		try {
			const queryParamDisabled = await mcpTokenUrlDisabled()
			const token = await UserService.createToken({
				requestBody: {
					label: `MCP server ${toolsetPath}`,
					workspace_id: workspace,
					scopes: [`mcp:toolset:${toolsetPath}`],
					read_only: false
				}
			})
			generatedToken = token
			if (!queryParamDisabled) {
				generatedTokenUrl = `${toolsetMcpUrl(workspace, toolsetPath)}?token=${token}`
			}
		} catch (e: any) {
			tokenError = e?.body ?? e?.message ?? String(e)
		} finally {
			creatingToken = false
		}
	}
</script>

<Modal2
	bind:isOpen
	title={`Connect to ${toolsetPath}`}
	fixedWidth="lg"
	fixedHeight="adaptive"
	formStyling
>
	<div class="flex w-full min-w-0 flex-col gap-5 py-1">
		{#if justCreated}
			<Alert type="success" title="MCP server created" size="xs">
				Your MCP server is live. Choose how your AI client should connect below.
			</Alert>
		{/if}

		<div class="flex flex-col gap-2">
			<div class="flex flex-col gap-0.5">
				<span class="text-xs font-semibold text-emphasis">OAuth URL</span>
				<p class="text-2xs text-secondary">
					Anyone with access to this MCP server in Windmill can connect with this URL, sign in as
					themselves, and run the scripts and flows they have permission to execute.
				</p>
			</div>
			<ClipboardPanel content={endpointUrl} size="sm" />
		</div>

		<div class="flex flex-col gap-3 pt-4 border-t border-light">
			<div class="flex flex-col gap-0.5">
				<span class="text-xs font-semibold text-emphasis">Token URL</span>
				<p class="text-2xs text-secondary">
					Create a URL with a scoped token for clients that do not support OAuth. Requests run on
					behalf of your account using your permissions.
				</p>
			</div>

			<div class="flex">
				<Button
					variant="default"
					unifiedSize="sm"
					startIcon={{ icon: KeyRound }}
					loading={creatingToken}
					onclick={handleCreateTokenUrl}
				>
					Create token URL
				</Button>
			</div>

			{#if tokenError}
				<Alert type="error" title="Could not create token" size="xs">
					{tokenError}
				</Alert>
			{/if}

			{#if generatedToken}
				<TokenDisplay
					token={generatedToken}
					mcpUrl={generatedTokenUrl || undefined}
					title={generatedTokenUrl
						? 'Token URL created (runs on behalf of your account)'
						: 'Token created (pass in Authorization: Bearer header)'}
					onClose={resetTokenState}
				/>
			{/if}
		</div>

		<div class="flex justify-end pt-2 border-t border-light">
			<Button variant="accent" unifiedSize="sm" onclick={() => (isOpen = false)}>Done</Button>
		</div>
	</div>
</Modal2>
