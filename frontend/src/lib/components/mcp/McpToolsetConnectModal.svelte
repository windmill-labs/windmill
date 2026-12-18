<script lang="ts">
	import Modal2 from '$lib/components/common/modal/Modal2.svelte'
	import { Alert, Button, CopyButton } from '$lib/components/common'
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
	let generatedTokenUrl = $state('')
	let generatedBearerToken = $state('')

	const endpointUrl = $derived(toolsetPath ? toolsetMcpUrl(workspace, toolsetPath) : '')

	function resetTokenState() {
		creatingToken = false
		tokenError = ''
		generatedTokenUrl = ''
		generatedBearerToken = ''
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
		generatedTokenUrl = ''
		generatedBearerToken = ''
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
			if (queryParamDisabled) {
				generatedBearerToken = token
			} else {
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
				Your MCP server is live. Connect using OAuth so each caller signs in as themselves, or
				create a scoped token URL to run tools on behalf of your account.
			</Alert>
		{/if}

		<div class="flex flex-col gap-1.5">
			<span class="text-xs font-semibold text-emphasis">OAuth URL (recommended)</span>
			<div
				class="flex min-w-0 items-center justify-between gap-2 rounded-md border border-light bg-surface-secondary px-2.5 py-1.5"
			>
				<code class="min-w-0 flex-1 text-xs text-primary truncate">{endpointUrl}</code>
				<CopyButton value={endpointUrl} />
			</div>
			<p class="text-2xs text-secondary">
				Share this URL so each user signs in with their own Windmill account and only runs tools
				they have permission to access.
			</p>
		</div>

		<div class="flex flex-col gap-2.5 pt-3 border-t border-light">
			<div class="flex flex-wrap items-center justify-between gap-2">
				<div class="flex flex-col gap-0.5 min-w-0 flex-1">
					<span class="text-xs font-semibold text-emphasis">Token URL (on behalf of you)</span>
					<p class="text-2xs text-secondary">
						For clients without OAuth, mint a scoped URL that runs tools under your account.
					</p>
				</div>
				<Button
					variant="default"
					unifiedSize="xs"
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

			{#if generatedTokenUrl}
				<Alert type="warning" title="Shown once — runs on behalf of your account" size="xs">
					<div class="flex min-w-0 flex-col gap-1.5 pt-1">
						<span>
							Anyone with this URL can call this MCP server's tools using your Windmill permissions.
							It is scoped to <code>mcp:toolset:{toolsetPath}</code>.
						</span>
						<div
							class="flex min-w-0 items-center justify-between gap-2 rounded-md border border-light bg-surface-primary px-2.5 py-1.5"
						>
							<code class="min-w-0 flex-1 text-xs text-primary truncate">{generatedTokenUrl}</code>
							<CopyButton value={generatedTokenUrl} />
						</div>
					</div>
				</Alert>
			{:else if generatedBearerToken}
				<Alert type="warning" title="Shown once — runs on behalf of your account" size="xs">
					<div class="flex min-w-0 flex-col gap-1.5 pt-1">
						<span>
							This instance does not allow <code>?token=</code> in URLs. Pass this scoped token in
							the <code>Authorization: Bearer</code> header instead.
						</span>
						<div
							class="flex min-w-0 items-center justify-between gap-2 rounded-md border border-light bg-surface-primary px-2.5 py-1.5"
						>
							<code class="min-w-0 flex-1 text-xs text-primary truncate">{generatedBearerToken}</code
							>
							<CopyButton value={generatedBearerToken} />
						</div>
					</div>
				</Alert>
			{/if}
		</div>

		<div class="flex justify-end pt-2 border-t border-light">
			<Button variant="accent" unifiedSize="sm" onclick={() => (isOpen = false)}>Done</Button>
		</div>
	</div>
</Modal2>
