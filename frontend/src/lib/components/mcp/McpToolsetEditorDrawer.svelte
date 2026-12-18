<script lang="ts">
	import { Alert, Button, CopyButton, Drawer, DrawerContent, Section } from '$lib/components/common'
	import TextInput from '$lib/components/text_input/TextInput.svelte'
	import Path from '$lib/components/Path.svelte'
	import Toggle from '$lib/components/Toggle.svelte'
	import McpScopeSelector from '$lib/components/mcp/McpScopeSelector.svelte'
	import McpToolsModal from '$lib/components/mcp/McpToolsModal.svelte'
	import { UserService } from '$lib/gen'
	import { mcpTokenUrlDisabled } from '$lib/mcpAuth'
	import { MCP_ROLE_INSTRUCTIONS_MAX_CHARS } from '$lib/workspaceRoles'
	import { sendUserToast } from '$lib/toast'
	import { logFeatureUsage } from '$lib/utils/featureUsage'
	import { Check, Eye, KeyRound, Save } from 'lucide-svelte'
	import {
		createMcpToolset,
		parseToolsetScopeString,
		previewMcpToolsetTools,
		setMcpToolsetEnabled,
		toolsetMcpUrl,
		toolsetScopesToStrings,
		updateMcpToolset,
		type McpToolset
	} from './mcpToolsetApi'
	import type { ToolsetEntry } from './toolsets.svelte'

	interface Props {
		workspace: string
		onSaved?: (path: string) => void
	}

	let { workspace, onSaved }: Props = $props()

	let drawer: Drawer | undefined = $state()
	let isEdit = $state(false)
	let showStepper = $state(false)
	let step = $state<'configure' | 'connect'>('configure')
	let canEdit = $state(true)
	let originalPath = $state('')
	let path = $state('')
	let pathError = $state('')
	let summary = $state('')
	let instructions = $state('')
	let enabled = $state(true)
	let togglingEnabled = $state(false)
	let scopeString = $state('')
	let initialScope = $state('')
	let saving = $state(false)
	let saveError = $state('')
	let formKey = $state(0)

	let previewOpen = $state(false)
	let previewLoading = $state(false)
	let previewEntries = $state<ToolsetEntry[]>([])

	let creatingToken = $state(false)
	let tokenError = $state('')
	let generatedTokenUrl = $state('')
	let generatedBearerToken = $state('')

	const parsed = $derived(parseToolsetScopeString(scopeString))
	const hasSelection = $derived(parsed.scripts.length > 0 || parsed.flows.length > 0)
	const instructionsTooLong = $derived(instructions.trim().length > MCP_ROLE_INSTRUCTIONS_MAX_CHARS)
	const endpointUrl = $derived(path ? toolsetMcpUrl(workspace, path) : '')

	function resetTokenState() {
		creatingToken = false
		tokenError = ''
		generatedTokenUrl = ''
		generatedBearerToken = ''
	}

	export function openNew() {
		isEdit = false
		showStepper = true
		step = 'configure'
		canEdit = true
		originalPath = ''
		path = ''
		pathError = ''
		summary = ''
		instructions = ''
		enabled = true
		scopeString = ''
		initialScope = ''
		saveError = ''
		resetTokenState()
		formKey += 1
		drawer?.openDrawer()
	}

	export function openEdit(toolset: McpToolset, editable = true) {
		isEdit = true
		showStepper = false
		step = 'configure'
		canEdit = editable
		originalPath = toolset.path
		path = toolset.path
		pathError = ''
		summary = toolset.summary ?? ''
		instructions = toolset.instructions ?? ''
		enabled = toolset.enabled
		const s = toolsetScopesToStrings(toolset.scripts, toolset.flows)
		scopeString = s
		initialScope = s
		saveError = ''
		resetTokenState()
		formKey += 1
		drawer?.openDrawer()
	}

	async function handleToggleEnabled(next: boolean) {
		if (!isEdit || !canEdit || !originalPath) return
		togglingEnabled = true
		try {
			await setMcpToolsetEnabled(workspace, originalPath, next)
			enabled = next
			logFeatureUsage('mcp_toolset', 'crud', { key: 'update' })
			sendUserToast(`${originalPath} ${next ? 'enabled' : 'disabled'}`)
			onSaved?.(originalPath)
		} catch (e: any) {
			sendUserToast(`Failed to update ${originalPath}: ${e?.message ?? String(e)}`, true)
		} finally {
			togglingEnabled = false
		}
	}

	async function handleCreateTokenUrl() {
		if (!isEdit || !originalPath) return
		creatingToken = true
		tokenError = ''
		generatedTokenUrl = ''
		generatedBearerToken = ''
		try {
			const queryParamDisabled = await mcpTokenUrlDisabled()
			const token = await UserService.createToken({
				requestBody: {
					label: `MCP server ${originalPath}`,
					workspace_id: workspace,
					scopes: [`mcp:toolset:${originalPath}`],
					read_only: false
				}
			})
			if (queryParamDisabled) {
				generatedBearerToken = token
			} else {
				generatedTokenUrl = `${toolsetMcpUrl(workspace, originalPath)}?token=${token}`
			}
		} catch (e: any) {
			tokenError = e?.body ?? e?.message ?? String(e)
		} finally {
			creatingToken = false
		}
	}

	async function handlePreviewTools() {
		if (!hasSelection) return
		previewLoading = true
		try {
			previewEntries = await previewMcpToolsetTools(workspace, parsed.scripts, parsed.flows)
			previewOpen = true
		} catch (e: any) {
			sendUserToast(`Could not load tools: ${e?.message ?? String(e)}`, true)
		} finally {
			previewLoading = false
		}
	}

	async function handleSave() {
		saveError = ''
		if (!path || pathError) {
			saveError = pathError || 'Enter a valid path for this MCP server.'
			return
		}
		if (!hasSelection) {
			saveError = 'Select at least one script or flow pattern.'
			return
		}
		if (instructionsTooLong) {
			saveError = `Instructions must be at most ${MCP_ROLE_INSTRUCTIONS_MAX_CHARS} characters.`
			return
		}

		saving = true
		try {
			if (isEdit) {
				await updateMcpToolset(workspace, originalPath, {
					path: path !== originalPath ? path : undefined,
					summary: summary.trim() || undefined,
					instructions: instructions.trim() || undefined,
					scripts: parsed.scripts,
					flows: parsed.flows,
					enabled
				})
				logFeatureUsage('mcp_toolset', 'crud', { key: 'update' })
				sendUserToast(`Updated MCP server ${path}`)
				resetTokenState()
				drawer?.closeDrawer()
				onSaved?.(path)
			} else {
				await createMcpToolset(workspace, {
					path,
					summary: summary.trim() || undefined,
					instructions: instructions.trim() || undefined,
					scripts: parsed.scripts,
					flows: parsed.flows,
					enabled
				})
				logFeatureUsage('mcp_toolset', 'crud', { key: 'create' })
				sendUserToast(`Created MCP server ${path}`)
				isEdit = true
				originalPath = path
				initialScope = scopeString
				resetTokenState()
				step = 'connect'
				onSaved?.(path)
			}
		} catch (e: any) {
			saveError = e?.message ?? String(e)
		} finally {
			saving = false
		}
	}
</script>

{#snippet connectOptions()}
	<div class="flex flex-col gap-3">
		<div class="flex flex-col gap-1.5">
			<span class="text-xs font-semibold text-emphasis">OAuth URL (recommended)</span>
			<div
				class="flex items-center justify-between gap-2 rounded-md border border-light bg-surface-secondary px-2.5 py-1.5"
			>
				<code class="text-xs text-primary truncate">{endpointUrl}</code>
				<CopyButton value={endpointUrl} />
			</div>
			<p class="text-2xs text-secondary">
				Share this URL so each user signs in with their own Windmill account and only runs tools
				they have permission to access.
			</p>
		</div>

		<div class="flex flex-col gap-2 pt-3 border-t border-light">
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
					<div class="flex flex-col gap-1.5 pt-1">
						<span>
							Anyone with this URL can call this MCP server's tools using your Windmill permissions.
							It is scoped to <code>mcp:toolset:{originalPath}</code>.
						</span>
						<div
							class="flex items-center justify-between gap-2 rounded-md border border-light bg-surface-primary px-2.5 py-1.5"
						>
							<code class="text-xs text-primary truncate">{generatedTokenUrl}</code>
							<CopyButton value={generatedTokenUrl} />
						</div>
					</div>
				</Alert>
			{:else if generatedBearerToken}
				<Alert type="warning" title="Shown once — runs on behalf of your account" size="xs">
					<div class="flex flex-col gap-1.5 pt-1">
						<span>
							This instance does not allow <code>?token=</code> in URLs. Pass this scoped token in
							the <code>Authorization: Bearer</code> header instead.
						</span>
						<div
							class="flex items-center justify-between gap-2 rounded-md border border-light bg-surface-primary px-2.5 py-1.5"
						>
							<code class="text-xs text-primary truncate">{generatedBearerToken}</code>
							<CopyButton value={generatedBearerToken} />
						</div>
					</div>
				</Alert>
			{/if}
		</div>
	</div>
{/snippet}

<Drawer bind:this={drawer} size="800px" on:close={resetTokenState}>
	<DrawerContent
		fullScreen
		title={step === 'connect'
			? `Connect to ${originalPath}`
			: isEdit
				? canEdit
					? `Edit MCP server ${originalPath}`
					: `View MCP server ${originalPath}`
				: 'New MCP server'}
		on:close={() => {
			resetTokenState()
			drawer?.closeDrawer()
		}}
	>
		{#snippet actions()}
			{#if step === 'connect'}
				<Button
					variant="default"
					unifiedSize="sm"
					onclick={() => {
						showStepper = false
						step = 'configure'
					}}
				>
					Edit settings
				</Button>
				<Button
					variant="accent"
					unifiedSize="sm"
					onclick={() => {
						resetTokenState()
						drawer?.closeDrawer()
					}}
				>
					Done
				</Button>
			{:else}
				<Button
					variant="default"
					unifiedSize="sm"
					startIcon={{ icon: Eye }}
					loading={previewLoading}
					disabled={!hasSelection}
					onclick={handlePreviewTools}
				>
					Preview tools
				</Button>
				{#if isEdit}
					<Toggle
						checked={enabled}
						disabled={!canEdit || togglingEnabled}
						options={{ right: 'enable', left: 'disable' }}
						on:change={(e) => handleToggleEnabled(e.detail)}
					/>
				{/if}
				{#if !isEdit || canEdit}
					<Button
						variant="accent"
						unifiedSize="sm"
						startIcon={{ icon: Save }}
						loading={saving}
						disabled={!path || Boolean(pathError) || !hasSelection || instructionsTooLong}
						onclick={handleSave}
					>
						{isEdit ? 'Save' : 'Create'}
					</Button>
				{/if}
			{/if}
		{/snippet}

		<div class="flex flex-col gap-6 py-1">
			{#if showStepper}
				<div class="flex items-center gap-2 text-xs pb-2 border-b border-light">
					<span
						class="inline-flex items-center gap-1.5 font-medium {step === 'configure'
							? 'text-emphasis'
							: 'text-secondary'}"
					>
						{#if step === 'connect'}
							<span
								class="inline-flex h-5 w-5 items-center justify-center rounded-full bg-surface-accent-primary text-white"
							>
								<Check size={12} />
							</span>
						{:else}
							<span
								class="inline-flex h-5 w-5 items-center justify-center rounded-full bg-surface-accent-primary text-white text-2xs font-semibold"
							>
								1
							</span>
						{/if}
						Configure
					</span>
					<span class="text-hint">→</span>
					<span
						class="inline-flex items-center gap-1.5 font-medium {step === 'connect'
							? 'text-emphasis'
							: 'text-secondary'}"
					>
						<span
							class="inline-flex h-5 w-5 items-center justify-center rounded-full text-2xs font-semibold {step ===
							'connect'
								? 'bg-surface-accent-primary text-white'
								: 'bg-surface-secondary text-secondary'}"
						>
							2
						</span>
						Connect
					</span>
				</div>
			{/if}

			{#if step === 'connect'}
				<Alert type="success" title="MCP server created" size="xs">
					Your MCP server is live. Connect using OAuth so each caller signs in as themselves, or
					create a scoped token URL to run tools on behalf of your account.
				</Alert>

				<Section headless>
					{@render connectOptions()}
				</Section>
			{:else}
				{#if saveError}
					<Alert type="error" title="Could not save MCP server" size="xs">
						{saveError}
					</Alert>
				{/if}

				{#key formKey}
					<Section headless>
						<div class="flex flex-col gap-5">
							<div class="flex flex-col gap-1">
								<label for="mcp-toolset-summary" class="text-xs font-semibold text-emphasis">
									Summary <span class="font-normal text-secondary">(optional)</span>
								</label>
								<TextInput
									inputProps={{
										id: 'mcp-toolset-summary',
										maxlength: 512,
										placeholder: 'Short summary to be displayed when listed',
										disabled: isEdit && !canEdit
									}}
									bind:value={summary}
									size="sm"
								/>
							</div>

							<div class="flex flex-col gap-1.5">
								<span class="text-xs font-semibold text-emphasis">Path</span>
								<Path
									bind:path
									bind:error={pathError}
									initialPath={originalPath}
									allowedExistingPath={isEdit ? originalPath : undefined}
									kind="mcp_toolset"
									namePlaceholder="crm_tools"
									workspaceOverride={workspace}
									disabled={isEdit && !canEdit}
								/>
								<p class="text-2xs text-secondary">
									Folder and extra permissions on this path control who can connect to this MCP
									server.
								</p>
								{#if !isEdit && endpointUrl}
									<p class="text-2xs text-hint">
										Endpoint URL: <code class="text-secondary">{endpointUrl}</code> — OAuth and token
										URL options appear on the next step.
									</p>
								{/if}
							</div>

							<div class="flex flex-col gap-1">
								<div class="flex items-center justify-between">
									<label for="mcp-toolset-instructions" class="text-xs font-semibold text-emphasis">
										Instructions for the AI client <span class="font-normal text-secondary"
											>(optional)</span
										>
									</label>
									<span
										class="text-2xs {instructionsTooLong
											? 'text-red-500 font-medium'
											: 'text-secondary'}"
									>
										{instructions.trim().length} / {MCP_ROLE_INSTRUCTIONS_MAX_CHARS}
									</span>
								</div>
								<TextInput
									underlyingInputEl="textarea"
									bind:value={instructions}
									inputProps={{
										id: 'mcp-toolset-instructions',
										rows: 3,
										maxlength: MCP_ROLE_INSTRUCTIONS_MAX_CHARS,
										disabled: isEdit && !canEdit,
										placeholder:
											'Guidance sent to the MCP client on connect (e.g. when to call which tool, conventions, caveats)'
									}}
									class="min-h-16 resize-y"
									size="sm"
								/>
							</div>
						</div>
					</Section>

					{#if isEdit && endpointUrl}
						<Section label="Connect">
							{@render connectOptions()}
						</Section>
					{/if}

					<Section label="Exposed scripts and flows">
						<div
							class="flex flex-col gap-2 {isEdit && !canEdit
								? 'pointer-events-none opacity-70'
								: ''}"
						>
							<McpScopeSelector
								workspaceId={workspace}
								bind:scope={scopeString}
								{initialScope}
								pathsOnly
								hideAll
								label=""
							/>
							<p class="text-2xs text-secondary">
								Evaluated from the caller's permissions: each user (or token creator) only sees and
								runs matching scripts and flows they are allowed to execute.
							</p>
						</div>
					</Section>
				{/key}
			{/if}
		</div>
	</DrawerContent>
</Drawer>

<McpToolsModal bind:open={previewOpen} entries={previewEntries} />
