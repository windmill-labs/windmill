<script lang="ts">
	import {
		Alert,
		Badge,
		Button,
		CopyButton,
		RadioCard
	} from '$lib/components/common'
	import Select from '$lib/components/select/Select.svelte'
	import MultiSelect from '$lib/components/select/MultiSelect.svelte'
	import { safeSelectItems } from '$lib/components/select/utils.svelte'
	import TextInput from '$lib/components/text_input/TextInput.svelte'
	import CopyableCodeBlock from '$lib/components/details/CopyableCodeBlock.svelte'
	import McpToolsModal from '$lib/components/mcp/McpToolsModal.svelte'
	import {
		ACCESS_SCOPES,
		MCP_FOLDERS_PREFIX
	} from '$lib/components/mcp/McpAccessPicker.svelte'
	import { ACCESS_HINTS } from '$lib/components/mcp/workspaceAccess'
	import type { ToolsetLevel } from '$lib/components/mcp/toolsets.svelte'
	import { FolderService, UserService, WorkspaceService } from '$lib/gen'
	import { workspaceStore } from '$lib/stores'
	import { apiBaseUrl } from '$lib/apiBaseUrl.svelte'
	import { base } from '$app/paths'
	import { sendUserToast } from '$lib/toast'
	import { logFeatureUsage } from '$lib/utils/featureUsage'
	import { json } from 'svelte-highlight/languages'
	import {
		ArrowLeft,
		ArrowRight,
		Check,
		Eye,
		KeyRound,
		Plug,
		ShieldCheck
	} from 'lucide-svelte'

	interface Props {
		/** Pre-lock workspace scope to the current workspace (e.g. from Home Connect drawer). */
		lockWorkspace?: boolean
		onClose?: () => void
	}

	let { lockWorkspace = false, onClose }: Props = $props()

	let step = $state<1 | 2>(1)

	// Step 1: Scope & access
	let workspaceMode = $state<'all' | 'specific'>(lockWorkspace ? 'specific' : 'all')
	let selectedWorkspace = $state<string>($workspaceStore ?? '')
	let workspaces = $state<Array<{ id: string; name: string }>>([])
	let accessLevel = $state<ToolsetLevel>('full')
	let selectedFolders = $state<string[]>([])
	let availableFolders = $state<string[]>([])

	// Step 2: Connect method
	let authMethod = $state<'oauth' | 'token'>('oauth')
	let tokenLabel = $state('Windmill MCP')
	let creatingToken = $state(false)
	let generatedToken = $state<string | null>(null)
	let tokenError = $state('')

	let toolsModalOpen = $state(false)

	$effect(() => {
		WorkspaceService.listUserWorkspaces()
			.then((res) => {
				workspaces = res.workspaces.map((w) => ({ id: w.id, name: w.name }))
				if (!selectedWorkspace && $workspaceStore) {
					selectedWorkspace = $workspaceStore
				}
			})
			.catch(() => {})
	})

	$effect(() => {
		if (workspaceMode !== 'specific' || !selectedWorkspace) {
			availableFolders = []
			selectedFolders = []
			return
		}
		FolderService.listFolderNames({ workspace: selectedWorkspace })
			.then((names) => {
				availableFolders = names
					.filter((n) => n !== 'app_groups' && n !== 'app_custom' && n !== 'app_themes')
					.map((n) => `f/${n}`)
			})
			.catch(() => {
				availableFolders = []
			})
	})

	const mcpOrigin = $derived(typeof window === 'undefined' ? '' : apiBaseUrl('mcp'))
	const mcpUrl = $derived(
		workspaceMode === 'specific' && selectedWorkspace && authMethod === 'oauth'
			? `${mcpOrigin}/api/mcp/w/${encodeURIComponent(selectedWorkspace)}/mcp`
			: `${mcpOrigin}/api/mcp`
	)

	const computedScopes = $derived.by(() => {
		const s = [...ACCESS_SCOPES[accessLevel]]
		if (workspaceMode === 'specific' && selectedWorkspace) {
			s.push(`mcp:workspaces:${selectedWorkspace}`)
		}
		if (selectedFolders.length > 0) {
			s.push(`${MCP_FOLDERS_PREFIX}${selectedFolders.join(',')}`)
		}
		return s
	})

	const clientSnippet = $derived.by(() => {
		if (authMethod === 'oauth') {
			return JSON.stringify(
				{
					mcpServers: {
						windmill: {
							url: mcpUrl
						}
					}
				},
				null,
				2
			)
		}
		return JSON.stringify(
			{
				mcpServers: {
					windmill: {
						url: mcpUrl,
						headers: {
							Authorization: `Bearer ${generatedToken ?? '<YOUR_TOKEN>'}`
						}
					}
				}
			},
			null,
			2
		)
	})

	function goToStep2() {
		step = 2
		logFeatureUsage('mcp', 'connect_wizard', {
			key: selectedFolders.length > 0 ? 'with_folders' : 'oauth_session'
		})
	}

	async function handleGenerateToken() {
		tokenError = ''
		creatingToken = true
		try {
			const token = await UserService.createToken({
				requestBody: {
					label: tokenLabel.trim() || 'Windmill MCP',
					scopes: computedScopes,
					workspace_id: workspaceMode === 'specific' ? selectedWorkspace || undefined : undefined
				}
			})
			generatedToken = token
			logFeatureUsage('mcp', 'connect_wizard', { key: 'token_session' })
			sendUserToast('MCP token created')
		} catch (e: any) {
			tokenError = e?.message ?? String(e)
		} finally {
			creatingToken = false
		}
	}
</script>

<div class="flex flex-col gap-5">
	<!-- Stepper indicator -->
	<div class="flex items-center gap-2 text-xs">
		<button
			type="button"
			class="flex items-center gap-1.5 font-medium {step === 1
				? 'text-emphasis'
				: 'text-secondary hover:text-primary'}"
			onclick={() => (step = 1)}
		>
			<span
				class="flex h-5 w-5 items-center justify-center rounded-full text-2xs font-semibold {step === 1
					? 'bg-accent text-white'
					: 'bg-surface-secondary text-primary'}"
			>
				{#if step > 1}
					<Check size={11} />
				{:else}
					1
				{/if}
			</span>
			Choose scope
		</button>
		<div class="h-px flex-1 bg-border-normal"></div>
		<button
			type="button"
			class="flex items-center gap-1.5 font-medium {step === 2
				? 'text-emphasis'
				: 'text-secondary hover:text-primary'}"
			onclick={goToStep2}
		>
			<span
				class="flex h-5 w-5 items-center justify-center rounded-full text-2xs font-semibold {step === 2
					? 'bg-accent text-white'
					: 'bg-surface-secondary text-primary'}"
			>
				2
			</span>
			Connect client
		</button>
	</div>

	{#if step === 1}
		<div class="flex flex-col gap-4">
			<!-- Workspace choice -->
			<div class="flex flex-col gap-1.5">
				<span class="text-xs font-semibold text-emphasis">Workspaces</span>
				<div class="grid grid-cols-1 gap-2 sm:grid-cols-2">
					<RadioCard
						label="All workspaces"
						description="Access any workspace you belong to via /api/mcp"
						selected={workspaceMode === 'all'}
						disabled={lockWorkspace}
						onSelect={() => !lockWorkspace && (workspaceMode = 'all')}
					/>
					<RadioCard
						label="Specific workspace"
						description="Limit this connection to one workspace"
						selected={workspaceMode === 'specific'}
						onSelect={() => (workspaceMode = 'specific')}
					/>
				</div>
				{#if workspaceMode === 'specific'}
					<div class="mt-1">
						<Select
							items={workspaces.map((w) => ({ value: w.id, label: `${w.name} (${w.id})` }))}
							bind:value={selectedWorkspace}
							disabled={lockWorkspace}
							placeholder="Choose a workspace"
						/>
					</div>
				{/if}
			</div>

			<!-- Session access level -->
			<div class="flex flex-col gap-1.5">
				<div class="flex items-center justify-between">
					<span class="text-xs font-semibold text-emphasis">Session access level</span>
					<Button
						variant="subtle"
						unifiedSize="2xs"
						startIcon={{ icon: Eye }}
						onclick={() => (toolsModalOpen = true)}
					>
						Show tools
					</Button>
				</div>
				<Select
					items={[
						{ value: 'full', label: 'Build and run (everything your role allows)' },
						{ value: 'read_run', label: 'Read and run' },
						{ value: 'read', label: 'Read only' }
					]}
					bind:value={accessLevel}
				/>
				<p class="text-2xs text-secondary">{ACCESS_HINTS[accessLevel]}</p>
			</div>

			<!-- Optional folder scope -->
			{#if workspaceMode === 'specific' && selectedWorkspace}
				<div class="flex flex-col gap-1">
					<span class="text-xs font-semibold text-emphasis">
						Folder scope <span class="font-normal text-secondary">(optional)</span>
					</span>
					<MultiSelect
						items={safeSelectItems(availableFolders)}
						bind:value={selectedFolders}
						placeholder="All accessible folders"
					/>
					<p class="text-2xs text-secondary">
						Restricts session tools (list, read, edit, run, deploy) to items under the selected
						folders.
					</p>
				</div>
			{/if}

			<!-- Discoverability cross-link to MCP Toolsets -->
			<div
				class="flex items-start gap-2.5 rounded-md border bg-surface-secondary/50 px-3 py-2.5 text-xs text-secondary"
			>
				<Plug size={15} class="mt-0.5 shrink-0 text-primary" />
				<div>
					<span class="font-medium text-primary">Need to expose specific scripts or flows as tools?</span>
					Global Windmill MCP is for AI sessions (build, read, run). To expose curated runnables as
					individual MCP tools, define an
					<a
						href="{base}/mcp"
						class="font-medium text-accent hover:underline"
						onclick={() => onClose?.()}
					>
						MCP Toolset
					</a>
					with its own URL.
				</div>
			</div>

			<div class="flex justify-end">
				<Button
					variant="accent"
					unifiedSize="sm"
					endIcon={{ icon: ArrowRight }}
					disabled={workspaceMode === 'specific' && !selectedWorkspace}
					onclick={goToStep2}
				>
					Continue
				</Button>
			</div>
		</div>
	{:else}
		<div class="flex flex-col gap-4">
			<!-- Auth method tabs -->
			<div class="grid grid-cols-1 gap-2 sm:grid-cols-2">
				<RadioCard
					label="Sign in with OAuth (Recommended)"
					description="No static secret — approve workspaces and scopes in your browser"
					selected={authMethod === 'oauth'}
					onSelect={() => (authMethod = 'oauth')}
				/>
				<RadioCard
					label="Bearer token"
					description="Generate a scoped token for clients without OAuth support"
					selected={authMethod === 'token'}
					onSelect={() => (authMethod = 'token')}
				/>
			</div>

			<!-- Endpoint URL -->
			<div class="flex flex-col gap-1">
				<div class="flex items-center gap-2">
					<span class="text-xs font-semibold text-emphasis">Windmill MCP URL</span>
					<Badge color="blue">Session</Badge>
					{#if authMethod === 'token' && selectedFolders.length > 0}
						<Badge color="indigo">{selectedFolders.length} folder scope(s)</Badge>
					{/if}
				</div>
				<div
					class="flex items-center justify-between gap-2 rounded-md border bg-surface-secondary px-2.5 py-1.5"
				>
					<code class="text-xs text-primary truncate">{mcpUrl}</code>
					<CopyButton value={mcpUrl} />
				</div>
			</div>

			{#if authMethod === 'oauth'}
				<div class="flex items-start gap-2 rounded-md border bg-surface-secondary/40 px-3 py-2 text-xs text-secondary">
					<ShieldCheck size={15} class="mt-0.5 shrink-0 text-green-600" />
					<span>
						Paste the URL above into Claude, ChatGPT, Cursor, or any Streamable HTTP MCP client.
						You'll be prompted to sign in and confirm your workspace, access level, and optional
						folder scopes.
						{#if selectedFolders.length > 0}
							<strong class="text-primary">
								Note: OAuth scopes are confirmed during browser sign-in — re-select your folders
								({selectedFolders.join(', ')}) on the approval screen.
							</strong>
						{/if}
					</span>
				</div>
			{:else}
				<div class="flex flex-col gap-2.5 rounded-md border p-3">
					<div class="flex flex-col gap-1">
						<label for="mcp-wizard-token-label" class="text-xs font-semibold text-emphasis">
							Token label
						</label>
						<div class="flex items-center gap-2">
							<div class="flex-1">
								<TextInput
									inputProps={{ id: 'mcp-wizard-token-label', placeholder: 'Windmill MCP' }}
									bind:value={tokenLabel}
									size="sm"
								/>
							</div>
							<Button
								variant="accent"
								unifiedSize="sm"
								startIcon={{ icon: KeyRound }}
								loading={creatingToken}
								onclick={handleGenerateToken}
							>
								{generatedToken ? 'Regenerate' : 'Create token'}
							</Button>
						</div>
					</div>
					{#if tokenError}
						<Alert type="error" title="Could not create token" size="xs">{tokenError}</Alert>
					{/if}
					{#if generatedToken}
						<Alert type="warning" title="Copy this token now — it won't be shown again" size="xs">
							<div class="mt-1 flex items-center justify-between gap-2 rounded bg-surface px-2 py-1">
								<code class="text-2xs break-all text-primary">{generatedToken}</code>
								<CopyButton value={generatedToken} />
							</div>
						</Alert>
					{/if}
				</div>
			{/if}

			<div class="flex flex-col gap-1">
				<span class="text-xs font-semibold text-emphasis">Client configuration (JSON)</span>
				<CopyableCodeBlock code={clientSnippet} language={json} wrap copyOnClick={false} />
			</div>

			<div class="flex items-center justify-between">
				<Button
					variant="default"
					unifiedSize="sm"
					startIcon={{ icon: ArrowLeft }}
					onclick={() => (step = 1)}
				>
					Back
				</Button>
				{#if onClose}
					<Button variant="default" unifiedSize="sm" onclick={onClose}>Done</Button>
				{/if}
			</div>
		</div>
	{/if}
</div>

<McpToolsModal bind:open={toolsModalOpen} level={accessLevel} />
