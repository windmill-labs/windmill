<script lang="ts">
	import CenteredPage from '$lib/components/CenteredPage.svelte'
	import PageHeader from '$lib/components/PageHeader.svelte'
	import {
		Alert,
		Badge,
		Button,
		ClearableInput,
		CopyButton,
		Drawer,
		DrawerContent,
		EmptyState,
		Skeleton,
		Tab,
		Tabs
	} from '$lib/components/common'
	import Toggle from '$lib/components/Toggle.svelte'
	import ConfirmationModal from '$lib/components/common/confirmationModal/ConfirmationModal.svelte'
	import ShareModal from '$lib/components/ShareModal.svelte'
	import ResourceEditorDrawer from '$lib/components/ResourceEditorDrawer.svelte'
	import McpConnect from '$lib/components/mcp/McpConnect.svelte'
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
	import { ResourceService, type Resource } from '$lib/gen'
	import { userStore, workspaceStore } from '$lib/stores'
	import { canWrite } from '$lib/utils'
	import { sendUserToast } from '$lib/toast'
	import { logFeatureUsage } from '$lib/utils/featureUsage'
	import { base } from '$app/paths'
	import {
		Cable,
		Eye,
		ExternalLink,
		Pencil,
		Plug,
		Plus,
		Share2,
		Shield,
		Sparkles,
		Trash2
	} from 'lucide-svelte'

	let activeTab = $state<'toolsets' | 'connections'>('toolsets')
	let search = $state('')

	let toolsets = $state<McpToolset[]>([])
	let loadingToolsets = $state(true)
	let toolsetsError = $state('')

	let connections = $state<Resource[]>([])
	let loadingConnections = $state(true)
	let connectionsError = $state('')

	let editorDrawer: McpToolsetEditorDrawer | undefined = $state()
	let shareModal: ShareModal | undefined = $state()
	let connectDrawer: Drawer | undefined = $state()
	let connectSeq = $state(0)
	let resourceEditorDrawer: ResourceEditorDrawer | undefined = $state()

	let previewOpen = $state(false)
	let previewEntries = $state<ToolsetEntry[]>([])
	let previewLoadingPath = $state<string | null>(null)

	let pendingDelete = $state<
		| { kind: 'toolset'; item: McpToolset }
		| { kind: 'connection'; item: Resource }
		| null
	>(null)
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

	const filteredConnections = $derived.by(() => {
		const q = search.trim().toLowerCase()
		if (!q) return connections
		return connections.filter(
			(c) =>
				c.path.toLowerCase().includes(q) ||
				(c.description ?? '').toLowerCase().includes(q)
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

	async function loadConnections(ws: string) {
		loadingConnections = true
		connectionsError = ''
		try {
			connections = await ResourceService.listResource({
				workspace: ws,
				resourceType: 'mcp',
				perPage: 200
			})
		} catch (e: any) {
			connectionsError = e?.message ?? String(e)
		} finally {
			loadingConnections = false
		}
	}

	$effect(() => {
		const ws = $workspaceStore
		if (!ws) return
		loadToolsets(ws)
		loadConnections(ws)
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

	function requestDeleteToolset(toolset: McpToolset) {
		pendingDelete = { kind: 'toolset', item: toolset }
	}

	function requestDeleteConnection(resource: Resource) {
		pendingDelete = { kind: 'connection', item: resource }
	}

	async function confirmDelete() {
		const target = pendingDelete
		const ws = $workspaceStore
		if (!target || !ws) return
		deleting = true
		try {
			if (target.kind === 'toolset') {
				await deleteMcpToolset(ws, target.item.path)
				logFeatureUsage('mcp_toolset', 'crud', { key: 'delete' })
				sendUserToast(`Deleted MCP toolset ${target.item.path}`)
				await loadToolsets(ws)
			} else {
				await ResourceService.deleteResource({ workspace: ws, path: target.item.path })
				sendUserToast(`Deleted MCP connection ${target.item.path}`)
				await loadConnections(ws)
			}
			pendingDelete = null
		} catch (e: any) {
			sendUserToast(`Failed to delete ${target.item.path}: ${e?.message ?? String(e)}`, true)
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

	function openConnectWindmillMcp() {
		window.location.hash = 'user-settings-mcp'
	}

	function openAddConnection() {
		connectSeq += 1
		connectDrawer?.openDrawer()
	}
</script>

<CenteredPage>
	<PageHeader
		title="MCP"
		tooltip="Expose workspace runnables as dedicated MCP toolsets, connect external AI clients to Windmill MCP, or manage outbound MCP connections for AI agents."
	>
		<div class="flex items-center gap-2">
			<Button
				variant="default"
				unifiedSize="sm"
				startIcon={{ icon: Sparkles }}
				onclick={openConnectWindmillMcp}
			>
				Connect Windmill MCP
			</Button>
			{#if activeTab === 'toolsets'}
				<Button
					variant="accent"
					unifiedSize="sm"
					startIcon={{ icon: Plus }}
					onclick={() => editorDrawer?.openNew()}
				>
					New toolset
				</Button>
			{:else}
				<Button
					variant="accent"
					unifiedSize="sm"
					startIcon={{ icon: Plus }}
					onclick={openAddConnection}
				>
					Add MCP connection
				</Button>
			{/if}
		</div>
	</PageHeader>

	<div class="mb-4">
		<Alert type="info" size="xs" title="MCP toolsets vs Windmill MCP">
			<div class="flex flex-wrap items-center justify-between gap-2">
				<span>
					<strong>MCP toolsets</strong> expose selected scripts &amp; flows at dedicated endpoints
					(<code class="text-2xs">/api/mcp/w/{$workspaceStore}/mcp/&lt;path&gt;</code>). Need the
					full AI session to build &amp; run across workspaces?
					<a
						href="#user-settings-mcp"
						class="font-medium underline"
						onclick={(e) => {
							e.preventDefault()
							openConnectWindmillMcp()
						}}
					>
						Connect Windmill MCP
					</a>
				</span>
				{#if $userStore?.is_admin || $userStore?.is_super_admin}
					<a
						href="{base}/workspace_settings?tab=roles"
						class="inline-flex items-center gap-1 font-medium underline shrink-0"
					>
						<Shield size={13} />
						Role MCP settings
						<ExternalLink size={11} />
					</a>
				{/if}
			</div>
		</Alert>
	</div>

	<div class="flex flex-col gap-3">
		<div class="flex flex-wrap items-center justify-between gap-3">
			<Tabs bind:selected={activeTab}>
				<Tab value="toolsets" label="MCP toolsets ({toolsets.length})" icon={Plug} />
				<Tab value="connections" label="MCP connections ({connections.length})" icon={Cable} />
			</Tabs>
			<div class="w-64">
				<ClearableInput
					bind:value={search}
					placeholder={activeTab === 'toolsets' ? 'Search toolsets...' : 'Search connections...'}
				/>
			</div>
		</div>

		{#if activeTab === 'toolsets'}
			{#if toolsetsError}
				<Alert type="error" title="Failed to load MCP toolsets" size="xs">
					{toolsetsError}
				</Alert>
			{:else if loadingToolsets}
				<div class="flex flex-col gap-2 py-2">
					<Skeleton layout={[[3]]} />
					<Skeleton layout={[[3]]} />
				</div>
			{:else if filteredToolsets.length === 0}
				<EmptyState
					icon={Plug}
					title={search ? 'No matching MCP toolsets' : 'No MCP toolsets yet'}
					description={search
						? 'Try a different search term.'
						: 'Define a toolset to expose a curated set of scripts and flows at its own MCP endpoint URL.'}
					action={!search
						? {
								label: 'New toolset',
								icon: Plus,
								variant: 'accent',
								onClick: () => editorDrawer?.openNew()
							}
						: undefined}
				/>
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
											{toolset.scripts.length} script {toolset.scripts.length === 1 ? 'rule' : 'rules'}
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
										title="Edit toolset"
										onclick={() => editorDrawer?.openEdit(toolset)}
									/>
									<Button
										variant="subtle"
										unifiedSize="xs"
										startIcon={{ icon: Trash2 }}
										iconOnly
										title="Delete toolset"
										onclick={() => requestDeleteToolset(toolset)}
									/>
								{/if}
							</div>
						</div>
					{/each}
				</div>
			{/if}
		{:else}
			<div class="mb-3 text-xs text-secondary">
				External MCP servers that Windmill AI chat and AI agents connect to as a client (stored as
				<code class="text-2xs">mcp</code> resources).
			</div>
			{#if connectionsError}
				<Alert type="error" title="Failed to load MCP connections" size="xs">
					{connectionsError}
				</Alert>
			{:else if loadingConnections}
				<div class="flex flex-col gap-2 py-2">
					<Skeleton layout={[[3]]} />
					<Skeleton layout={[[3]]} />
				</div>
			{:else if filteredConnections.length === 0}
				<EmptyState
					icon={Cable}
					title={search ? 'No matching MCP connections' : 'No MCP connections yet'}
					description={search
						? 'Try a different search term.'
						: 'Connect an external MCP server so Windmill AI chat and AI agents can call its tools.'}
					action={!search
						? {
								label: 'Add MCP connection',
								icon: Plus,
								variant: 'accent',
								onClick: openAddConnection
							}
						: undefined}
				/>
			{:else}
				<div class="divide-y divide-border-light rounded-md border border-light bg-surface-tertiary">
					{#each filteredConnections as conn (conn.path)}
						{@const writable = canWrite(conn.path, conn.extra_perms ?? {}, $userStore)}
						<div class="flex items-center justify-between gap-3 px-4 py-3">
							<div class="min-w-0 flex-1 flex flex-col gap-0.5">
								<span class="text-sm font-semibold text-emphasis truncate">{conn.path}</span>
								{#if conn.description}
									<span class="text-xs text-secondary truncate">{conn.description}</span>
								{/if}
							</div>
							<div class="flex items-center gap-1.5 shrink-0">
								{#if writable}
									<Button
										variant="subtle"
										unifiedSize="xs"
										startIcon={{ icon: Share2 }}
										iconOnly
										title="Share permissions"
										onclick={() => shareModal?.openDrawer(conn.path, 'resource')}
									/>
									<Button
										variant="subtle"
										unifiedSize="xs"
										startIcon={{ icon: Pencil }}
										iconOnly
										title="Edit connection"
										onclick={() => resourceEditorDrawer?.initEdit(conn.path)}
									/>
									<Button
										variant="subtle"
										unifiedSize="xs"
										startIcon={{ icon: Trash2 }}
										iconOnly
										title="Delete connection"
										onclick={() => requestDeleteConnection(conn)}
									/>
								{/if}
							</div>
						</div>
					{/each}
				</div>
			{/if}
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

<ShareModal bind:this={shareModal} on:change={() => $workspaceStore && loadToolsets($workspaceStore)} />

<ResourceEditorDrawer
	bind:this={resourceEditorDrawer}
	on:refresh={() => $workspaceStore && loadConnections($workspaceStore)}
/>

<Drawer bind:this={connectDrawer} size="600px">
	<DrawerContent title="Add MCP connection" on:close={() => connectDrawer?.closeDrawer()}>
		{#if $workspaceStore}
			{#key connectSeq}
				<McpConnect
					bordered={false}
					workspace={$workspaceStore}
					onConnected={async () => {
						connectDrawer?.closeDrawer()
						if ($workspaceStore) await loadConnections($workspaceStore)
					}}
				/>
			{/key}
		{/if}
	</DrawerContent>
</Drawer>

<McpToolsModal bind:open={previewOpen} entries={previewEntries} />

<ConfirmationModal
	open={pendingDelete !== null}
	type="danger"
	title={pendingDelete?.kind === 'toolset' ? 'Delete MCP toolset' : 'Delete MCP connection'}
	confirmationText="Delete"
	loading={deleting}
	onConfirmed={confirmDelete}
	onCanceled={() => (pendingDelete = null)}
>
	{#if pendingDelete?.kind === 'toolset'}
		Delete MCP toolset <code class="font-mono text-xs">{pendingDelete.item.path}</code>? Clients
		using its URL will lose access.
	{:else if pendingDelete?.kind === 'connection'}
		Delete MCP connection <code class="font-mono text-xs">{pendingDelete.item.path}</code>?
	{/if}
</ConfirmationModal>
