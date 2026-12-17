<script lang="ts">
	import { Alert, Button, CopyButton, Drawer, DrawerContent } from '$lib/components/common'
	import TextInput from '$lib/components/text_input/TextInput.svelte'
	import Path from '$lib/components/Path.svelte'
	import Toggle from '$lib/components/Toggle.svelte'
	import McpScopeSelector from '$lib/components/mcp/McpScopeSelector.svelte'
	import McpToolsModal from '$lib/components/mcp/McpToolsModal.svelte'
	import { MCP_ROLE_INSTRUCTIONS_MAX_CHARS } from '$lib/workspaceRoles'
	import { sendUserToast } from '$lib/toast'
	import { logFeatureUsage } from '$lib/utils/featureUsage'
	import { Eye, Save } from 'lucide-svelte'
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
	let canEdit = $state(true)
	let originalPath = $state('')
	let path = $state('')
	let pathError = $state('')
	let description = $state('')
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

	const parsed = $derived(parseToolsetScopeString(scopeString))
	const hasSelection = $derived(parsed.scripts.length > 0 || parsed.flows.length > 0)
	const instructionsTooLong = $derived(instructions.trim().length > MCP_ROLE_INSTRUCTIONS_MAX_CHARS)
	const endpointUrl = $derived(path ? toolsetMcpUrl(workspace, path) : '')

	export function openNew() {
		isEdit = false
		canEdit = true
		originalPath = ''
		path = ''
		pathError = ''
		description = ''
		instructions = ''
		enabled = true
		scopeString = ''
		initialScope = ''
		saveError = ''
		formKey += 1
		drawer?.openDrawer()
	}

	export function openEdit(toolset: McpToolset, editable = true) {
		isEdit = true
		canEdit = editable
		originalPath = toolset.path
		path = toolset.path
		pathError = ''
		description = toolset.description ?? ''
		instructions = toolset.instructions ?? ''
		enabled = toolset.enabled
		const s = toolsetScopesToStrings(toolset.scripts, toolset.flows)
		scopeString = s
		initialScope = s
		saveError = ''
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
					description: description.trim() || undefined,
					instructions: instructions.trim() || undefined,
					scripts: parsed.scripts,
					flows: parsed.flows,
					enabled
				})
				logFeatureUsage('mcp_toolset', 'crud', { key: 'update' })
				sendUserToast(`Updated MCP server ${path}`)
			} else {
				await createMcpToolset(workspace, {
					path,
					description: description.trim() || undefined,
					instructions: instructions.trim() || undefined,
					scripts: parsed.scripts,
					flows: parsed.flows,
					enabled
				})
				logFeatureUsage('mcp_toolset', 'crud', { key: 'create' })
				sendUserToast(`Created MCP server ${path}`)
			}
			drawer?.closeDrawer()
			onSaved?.(path)
		} catch (e: any) {
			saveError = e?.message ?? String(e)
		} finally {
			saving = false
		}
	}
</script>

<Drawer bind:this={drawer} size="800px">
	<DrawerContent
		fullScreen
		title={isEdit
			? canEdit
				? `Edit MCP server ${originalPath}`
				: `View MCP server ${originalPath}`
			: 'New MCP server'}
		on:close={() => drawer?.closeDrawer()}
	>
		{#snippet actions()}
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
		{/snippet}

		<div class="flex flex-col gap-5 py-1">
			{#if saveError}
				<Alert type="error" title="Could not save MCP server" size="xs">
					{saveError}
				</Alert>
			{/if}

			{#key formKey}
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
						Folder and extra permissions on this path control who can connect to this MCP server.
					</p>
				</div>

				{#if endpointUrl}
					<div class="flex flex-col gap-1">
						<span class="text-xs font-semibold text-emphasis">MCP endpoint URL</span>
						<div
							class="flex items-center justify-between gap-2 rounded-md border border-light bg-surface-secondary px-2.5 py-1.5"
						>
							<code class="text-xs text-primary truncate">{endpointUrl}</code>
							<CopyButton value={endpointUrl} />
						</div>
						<p class="text-2xs text-secondary">
							Point any MCP client at this URL. Callers authenticate via Windmill OAuth or a bearer
							token and only see runnables they have permission to run.
						</p>
					</div>
				{/if}

				<div class="flex flex-col gap-1">
					<label for="mcp-toolset-description" class="text-xs font-semibold text-emphasis">
						Description <span class="font-normal text-secondary">(optional)</span>
					</label>
					<TextInput
						inputProps={{
							id: 'mcp-toolset-description',
							placeholder: 'Short summary shown in the MCP servers list',
							disabled: isEdit && !canEdit
						}}
						bind:value={description}
						size="sm"
					/>
				</div>

				<div
					class="flex flex-col gap-1.5 {isEdit && !canEdit
						? 'pointer-events-none opacity-70'
						: ''}"
				>
					<span class="text-xs font-semibold text-emphasis">Exposed scripts and flows</span>
					<McpScopeSelector
						workspaceId={workspace}
						bind:scope={scopeString}
						{initialScope}
						pathsOnly
					/>
				</div>

				<div class="flex flex-col gap-1">
					<div class="flex items-center justify-between">
						<label for="mcp-toolset-instructions" class="text-xs font-semibold text-emphasis">
							Instructions for the AI client <span class="font-normal text-secondary"
								>(optional)</span
							>
						</label>
						<span
							class="text-2xs {instructionsTooLong ? 'text-red-500 font-medium' : 'text-secondary'}"
						>
							{instructions.trim().length} / {MCP_ROLE_INSTRUCTIONS_MAX_CHARS}
						</span>
					</div>
					<TextInput
						underlyingInputEl="textarea"
						bind:value={instructions}
						inputProps={{
							id: 'mcp-toolset-instructions',
							rows: 4,
							maxlength: MCP_ROLE_INSTRUCTIONS_MAX_CHARS,
							disabled: isEdit && !canEdit,
							placeholder:
								'Guidance sent to the MCP client on connect (e.g. when to call which tool, conventions, caveats)'
						}}
						class="min-h-20 resize-y"
						size="sm"
					/>
				</div>
			{/key}
		</div>
	</DrawerContent>
</Drawer>

<McpToolsModal bind:open={previewOpen} entries={previewEntries} />
