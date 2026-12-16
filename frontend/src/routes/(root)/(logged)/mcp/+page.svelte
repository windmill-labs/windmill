<script lang="ts">
	import CenteredPage from '$lib/components/CenteredPage.svelte'
	import PageHeader from '$lib/components/PageHeader.svelte'
	import {
		Alert,
		Badge,
		Button,
		ClearableInput,
		CopyButton,
		EmptyState,
		Skeleton
	} from '$lib/components/common'
	import Toggle from '$lib/components/Toggle.svelte'
	import ConfirmationModal from '$lib/components/common/confirmationModal/ConfirmationModal.svelte'
	import ShareModal from '$lib/components/ShareModal.svelte'
	import McpToolsetEditorDrawer from '$lib/components/mcp/McpToolsetEditorDrawer.svelte'
	import McpToolsModal from '$lib/components/mcp/McpToolsModal.svelte'
	import {
		deleteMcpToolset,
		listMcpToolsets,
		previewMcpToolsetTools,
		setMcpToolsetEnabled,
		toolsetMcpUrl,
		type McpToolset
	} from '$lib/components/mcp/mcpToolsetApi'
	import type { ToolsetEntry } from '$lib/components/mcp/toolsets.svelte'
	import { userStore, workspaceStore } from '$lib/stores'
	import { canWrite } from '$lib/utils'
	import { sendUserToast } from '$lib/toast'
	import { logFeatureUsage } from '$lib/utils/featureUsage'
	import { Eye, Pencil, Plug, Plus, Share2, Trash2 } from 'lucide-svelte'

	let search = $state('')

	let toolsets = $state<McpToolset[]>([])
	let loadingToolsets = $state(true)
	let toolsetsError = $state('')

	let editorDrawer: McpToolsetEditorDrawer | undefined = $state()
	let shareModal: ShareModal | undefined = $state()

	let previewOpen = $state(false)
	let previewEntries = $state<ToolsetEntry[]>([])
	let previewLoadingPath = $state<string | null>(null)

	let pendingDelete = $state<McpToolset | null>(null)
	let deleting = $state(false)

	const filteredToolsets = $derived.by(() => {
		const q = search.trim().toLowerCase()
		if (!q) return toolsets
		return toolsets.filter(
			(t) =>
				t.path.toLowerCase().includes(q) ||
				(t.description ?? '').toLowerCase().includes(q) ||
				t.scripts.some((s) => s.toLowerCase().includes(q)) ||
				t.flows.some((f) => f.toLowerCase().includes(q))
		)
	})

	async function loadToolsets(ws: string) {
		loadingToolsets = true
		toolsetsError = ''
		try {
			toolsets = await listMcpToolsets(ws, { perPage: 200 })
		} catch (e: any) {
			toolsetsError = e?.message ?? String(e)
		} finally {
			loadingToolsets = false
		}
	}

	$effect(() => {
		const ws = $workspaceStore
		if (!ws) return
		loadToolsets(ws)
	})

	async function handleToggleEnabled(toolset: McpToolset, next: boolean) {
		const ws = $workspaceStore
		if (!ws) return
		try {
			await setMcpToolsetEnabled(ws, toolset.path, next)
			toolset.enabled = next
			logFeatureUsage('mcp_toolset', 'crud', { key: 'update' })
			sendUserToast(`${toolset.path} ${next ? 'enabled' : 'disabled'}`)
		} catch (e: any) {
			sendUserToast(`Failed to update ${toolset.path}: ${e?.message ?? String(e)}`, true)
		}
	}

	async function confirmDelete() {
		const target = pendingDelete
		const ws = $workspaceStore
		if (!target || !ws) return
		deleting = true
		try {
			await deleteMcpToolset(ws, target.path)
			logFeatureUsage('mcp_toolset', 'crud', { key: 'delete' })
			sendUserToast(`Deleted MCP server ${target.path}`)
			await loadToolsets(ws)
			pendingDelete = null
		} catch (e: any) {
			sendUserToast(`Failed to delete ${target.path}: ${e?.message ?? String(e)}`, true)
		} finally {
			deleting = false
		}
	}

	async function handlePreviewToolset(toolset: McpToolset) {
		const ws = $workspaceStore
		if (!ws) return
		previewLoadingPath = toolset.path
		try {
			previewEntries = await previewMcpToolsetTools(ws, toolset.scripts, toolset.flows)
			previewOpen = true
		} catch (e: any) {
			sendUserToast(`Could not load tools: ${e?.message ?? String(e)}`, true)
		} finally {
			previewLoadingPath = null
		}
	}
</script>

<CenteredPage>
	<PageHeader title="MCP servers">
		{#snippet tooltipContent()}
			Each MCP server lets AI clients run the scripts and flows you pick, at its own URL.
			<br />
			If you want to build with MCP, use the
			<a href="#user-settings-mcp" class="underline">Windmill MCP</a> instead.
		{/snippet}
		<Button
			variant="accent"
			unifiedSize="sm"
			startIcon={{ icon: Plus }}
			onclick={() => editorDrawer?.openNew()}
		>
			New MCP server
		</Button>
	</PageHeader>

	<div class="flex flex-col gap-3">
		{#if toolsets.length > 0}
			<div class="flex justify-end">
				<div class="w-64">
					<ClearableInput bind:value={search} placeholder="Search MCP servers..." />
				</div>
			</div>
		{/if}

		{#if toolsetsError}
			<Alert type="error" title="Failed to load MCP servers" size="xs">
				{toolsetsError}
			</Alert>
		{:else if loadingToolsets}
			<div class="flex flex-col gap-2 py-2">
				<Skeleton layout={[[3]]} />
				<Skeleton layout={[[3]]} />
			</div>
		{:else if filteredToolsets.length === 0}
			{#if search}
				<EmptyState
					icon={Plug}
					title="No matching MCP servers"
					description="Try a different search term."
				/>
			{:else}
				<div class="flex flex-col gap-3">
					<EmptyState
						icon={Plug}
						title="No MCP servers yet"
						description="An MCP server gives an AI client its own URL, where it can run only the scripts and flows you pick."
					>
						<Button
							variant="default"
							unifiedSize="md"
							startIcon={{ icon: Plus }}
							onclick={() => editorDrawer?.openNew()}
						>
							New MCP server
						</Button>
					</EmptyState>
					<p class="text-2xs font-normal text-hint">
						To let an AI client write, edit and deploy your own scripts, flows and apps, connect the
						<a href="#user-settings-mcp" class="text-accent hover:underline">Windmill MCP</a> instead.
					</p>
				</div>
			{/if}
		{:else}
			<div class="divide-y divide-border-light rounded-md border border-light bg-surface-tertiary">
				{#each filteredToolsets as toolset (toolset.path)}
					{@const writable = canWrite(toolset.path, toolset.extra_perms ?? {}, $userStore)}
					{@const url = toolsetMcpUrl($workspaceStore ?? '', toolset.path)}
					<div class="flex flex-col gap-2 px-4 py-3 sm:flex-row sm:items-center sm:justify-between">
						<div class="min-w-0 flex-1 flex flex-col gap-1">
							<div class="flex flex-wrap items-center gap-2">
								<button
									type="button"
									class="text-sm font-semibold text-emphasis hover:underline truncate"
									onclick={() => editorDrawer?.openEdit(toolset)}
								>
									{toolset.path}
								</button>
								<Badge color={toolset.enabled ? 'green' : 'gray'}>
									{toolset.enabled ? 'Enabled' : 'Disabled'}
								</Badge>
								{#if toolset.scripts.length > 0}
									<Badge color="blue">
										{toolset.scripts.length} script {toolset.scripts.length === 1
											? 'rule'
											: 'rules'}
									</Badge>
								{/if}
								{#if toolset.flows.length > 0}
									<Badge color="indigo">
										{toolset.flows.length} flow {toolset.flows.length === 1 ? 'rule' : 'rules'}
									</Badge>
								{/if}
							</div>
							{#if toolset.description}
								<p class="text-xs text-secondary truncate">{toolset.description}</p>
							{/if}
							<div class="flex items-center gap-1.5 text-2xs text-secondary">
								<code class="rounded bg-surface-secondary px-1.5 py-0.5 truncate max-w-lg">
									{url}
								</code>
								<CopyButton value={url} />
							</div>
						</div>

						<div class="flex items-center gap-1.5 shrink-0">
							{#if writable}
								<Toggle
									checked={toolset.enabled}
									size="xs"
									on:change={(e) => handleToggleEnabled(toolset, e.detail)}
								/>
							{/if}
							<Button
								variant="subtle"
								unifiedSize="xs"
								startIcon={{ icon: Eye }}
								loading={previewLoadingPath === toolset.path}
								onclick={() => handlePreviewToolset(toolset)}
							>
								Tools
							</Button>
							{#if writable}
								<Button
									variant="subtle"
									unifiedSize="xs"
									startIcon={{ icon: Share2 }}
									iconOnly
									title="Share permissions"
									onclick={() => shareModal?.openDrawer(toolset.path, 'mcp_toolset')}
								/>
								<Button
									variant="subtle"
									unifiedSize="xs"
									startIcon={{ icon: Pencil }}
									iconOnly
									title="Edit MCP server"
									onclick={() => editorDrawer?.openEdit(toolset)}
								/>
								<Button
									variant="subtle"
									unifiedSize="xs"
									startIcon={{ icon: Trash2 }}
									iconOnly
									title="Delete MCP server"
									onclick={() => (pendingDelete = toolset)}
								/>
							{/if}
						</div>
					</div>
				{/each}
			</div>
		{/if}
	</div>
</CenteredPage>

{#if $workspaceStore}
	<McpToolsetEditorDrawer
		bind:this={editorDrawer}
		workspace={$workspaceStore}
		onSaved={() => $workspaceStore && loadToolsets($workspaceStore)}
		onShare={(p) => shareModal?.openDrawer(p, 'mcp_toolset')}
	/>
{/if}

<ShareModal
	bind:this={shareModal}
	on:change={() => $workspaceStore && loadToolsets($workspaceStore)}
/>

<McpToolsModal bind:open={previewOpen} entries={previewEntries} />

<ConfirmationModal
	open={pendingDelete !== null}
	type="danger"
	title="Delete MCP server"
	confirmationText="Delete"
	loading={deleting}
	onConfirmed={confirmDelete}
	onCanceled={() => (pendingDelete = null)}
>
	{#if pendingDelete}
		Delete MCP server <code class="font-mono text-xs">{pendingDelete.path}</code>? Clients using its
		URL will lose access.
	{/if}
</ConfirmationModal>
