<script lang="ts">
	import { untrack } from 'svelte'
	import { MediaQuery } from 'svelte/reactivity'
	import { page } from '$app/stores'
	import { twMerge } from 'tailwind-merge'
	import CenteredPage from '$lib/components/CenteredPage.svelte'
	import PageHeader from '$lib/components/PageHeader.svelte'
	import NoDirectDeployAlert from '$lib/components/NoDirectDeployAlert.svelte'
	import { Alert, Button, EmptyState, Skeleton } from '$lib/components/common'
	import ConfirmationModal from '$lib/components/common/confirmationModal/ConfirmationModal.svelte'
	import Dropdown from '$lib/components/DropdownV2.svelte'
	import ListFilters from '$lib/components/home/ListFilters.svelte'
	import NoItemFound from '$lib/components/home/NoItemFound.svelte'
	import TreeViewControls from '$lib/components/home/TreeViewControls.svelte'
	import TreeViewRoot from '$lib/components/home/TreeViewRoot.svelte'
	import { TreeViewState } from '$lib/components/home/treeViewState.svelte'
	import type { ItemType } from '$lib/components/home/treeViewUtils'
	import SearchItems from '$lib/components/SearchItems.svelte'
	import SharedBadge from '$lib/components/SharedBadge.svelte'
	import ShareModal from '$lib/components/ShareModal.svelte'
	import Toggle from '$lib/components/Toggle.svelte'
	import McpToolsetConnectModal from '$lib/components/mcp/McpToolsetConnectModal.svelte'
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
	import {
		canWrite,
		copyToClipboard,
		displayDate,
		getLocalSetting,
		storeLocalSetting
	} from '$lib/utils'
	import { useEditRights, useTriggerLock } from '$lib/operatorWriteRights'
	import { isNewTabClick } from '$lib/navigation'
	import { sendUserToast } from '$lib/toast'
	import { logFeatureUsage } from '$lib/utils/featureUsage'
	import { ClipboardCopy, Eye, Pen, Plug, Plus, Trash, UserPlus } from 'lucide-svelte'

	const triggerLock = useTriggerLock()
	const editRights = useEditRights()
	const wide = new MediaQuery('min-width: 768px')

	const isAdmin = $derived(!!($userStore?.is_admin || $userStore?.is_super_admin))

	let toolsets = $state<McpToolset[]>([])
	let loadingToolsets = $state(true)
	let toolsetsError = $state('')
	let canDirectDeploy = $state(true)

	let editorDrawer: McpToolsetEditorDrawer | undefined = $state()
	let connectModal: McpToolsetConnectModal | undefined = $state()
	let shareModal: ShareModal | undefined = $state()

	let previewOpen = $state(false)
	let previewEntries = $state<ToolsetEntry[]>([])
	let previewLoadingPath = $state<string | null>(null)

	let pendingDelete = $state<McpToolset | null>(null)
	let deleting = $state(false)

	let filter = $state('')
	let filteredItems: (McpToolset & { marked?: any })[] | undefined = $state([])
	let ownerFilter: string | undefined = $state(undefined)
	let nbDisplayed = $state(15)

	const tree = new TreeViewState('mcpServersTreeView')
	const treeForceExpanded = $derived(filter !== '' || ownerFilter !== undefined)

	const FILTER_USER_FOLDER_SETTING_NAME = 'user_and_folders_only'
	let filterUserFolders = $state(getLocalSetting(FILTER_USER_FOLDER_SETTING_NAME) == 'true')
	$effect(() => {
		storeLocalSetting(FILTER_USER_FOLDER_SETTING_NAME, filterUserFolders ? 'true' : undefined)
	})

	let lastWorkspace = untrack(() => $workspaceStore)
	$effect.pre(() => {
		const ws = $workspaceStore
		if (ws === lastWorkspace) return
		lastWorkspace = ws
		ownerFilter = undefined
	})

	const preFilteredItems = $derived(
		toolsets.filter((item) => {
			if ($workspaceStore === 'admins' || !filterUserFolders) return true
			return (
				!item.path.startsWith('u/') || item.path.startsWith('u/' + $userStore?.username + '/')
			)
		})
	)

	const owners = $derived(
		Array.from(
			new Set(
				(filteredItems ?? [])
					.map((t) => t.path)
					.filter(Boolean)
					.map((p) => p.split('/').slice(0, 2).join('/'))
			)
		).sort()
	)

	const items = $derived(
		(filter !== '' ? filteredItems : preFilteredItems)?.filter(
			(x) => ownerFilter === undefined || x.path.startsWith(ownerFilter + '/')
		)
	)

	const canCreate = $derived(canDirectDeploy && editRights.roleCanAuthor('trigger'))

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

	let hashHandled = false
	$effect(() => {
		if (!hashHandled && toolsets.length > 0 && editorDrawer) {
			const hash = $page.url.hash
			if (hash.length > 1) {
				const targetPath = hash.slice(1)
				const match = toolsets.find((t) => t.path === targetPath)
				if (match) {
					hashHandled = true
					const canEdit = editRights.canEditItem('trigger', match.path, match.extra_perms)
					editorDrawer.openEdit(match, canEdit)
				}
			}
		}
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

	function scopePreview(toolset: McpToolset): string {
		if (
			toolset.scripts.length === 1 &&
			toolset.scripts[0] === '*' &&
			toolset.flows.length === 1 &&
			toolset.flows[0] === '*'
		) {
			return 'all scripts and flows'
		}
		const patterns = Array.from(new Set([...toolset.scripts, ...toolset.flows]))
		return patterns.join(', ')
	}
</script>

<SearchItems
	{filter}
	items={preFilteredItems}
	bind:filteredItems
	f={(x) => x.path + ' ' + (x.summary ?? '') + ' ' + x.scripts.join(' ') + ' ' + x.flows.join(' ')}
/>

{#snippet serverRow(row: McpToolset & { marked?: any }, inTree: boolean, depth: number)}
	{@const canEdit = editRights.canEditItem('trigger', row.path, row.extra_perms)}
	{@const url = toolsetMcpUrl($workspaceStore ?? '', row.path)}
	<div
		class={twMerge(
			'bg-surface-tertiary hover:bg-surface-hover w-full items-center px-4 py-2 gap-4 flex flex-col',
			inTree
				? 'border-b'
				: 'first-of-type:!border-t-0 first-of-type:rounded-t-md last-of-type:rounded-b-md'
		)}
		style={depth > 0 ? `padding-left: ${(depth + 1) * 16}px;` : ''}
	>
		<div class="w-full flex flex-wrap xl:flex-nowrap gap-x-3 md:gap-x-5 gap-y-2 items-center">
			<div class="text-secondary shrink-0">
				<Plug size={16} />
			</div>

			<a
				href="#{row.path}"
				onclick={(e) => {
					if (isNewTabClick(e)) return
					editorDrawer?.openEdit(row, canEdit)
				}}
				class="min-w-0 md:min-w-[8rem] basis-0 xl:basis-auto grow hover:underline decoration-gray-400"
			>
				<div class="text-emphasis flex-wrap text-left text-xs font-semibold truncate">
					{row.summary || row.path}
				</div>
				{#if row.summary}
					<div class="text-secondary text-xs truncate text-left font-light">{row.path}</div>
				{/if}
				{#if row.scripts.length > 0 || row.flows.length > 0}
					<div class="text-secondary text-xs truncate text-left font-light">
						tools: {scopePreview(row)}
					</div>
				{/if}
			</a>

			<div
				class="order-last basis-full pl-7 md:pl-9 xl:order-none xl:basis-auto xl:pl-0 flex flex-wrap gap-1 items-center min-w-0 [&:not(:has(*))]:hidden"
			>
				<SharedBadge
					canWrite={canWrite(row.path, row.extra_perms ?? {}, $userStore)}
					extraPerms={row.extra_perms}
				/>
			</div>

			<div class="flex items-center justify-end gap-2 shrink-0" title={$triggerLock}>
				<Toggle
					checked={row.enabled}
					disabled={!canEdit}
					on:change={(e) => handleToggleEnabled(row, e.detail)}
				/>
			</div>

			<div class="flex gap-2 items-center justify-end shrink-0">
				<Button
					onclick={() => connectModal?.open(row.path)}
					variant="subtle"
					unifiedSize="md"
					startIcon={{ icon: Plug }}
					wrapperClasses="max-md:hidden"
				>
					Connect
				</Button>
				<Button
					onclick={() => handlePreviewToolset(row)}
					loading={previewLoadingPath === row.path}
					variant="subtle"
					unifiedSize="md"
					startIcon={{ icon: Eye }}
					wrapperClasses="max-md:hidden"
				>
					Tools
				</Button>
				<Button
					onclick={() => editorDrawer?.openEdit(row, canEdit)}
					unifiedSize="md"
					startIcon={canEdit ? { icon: Pen } : { icon: Eye }}
					variant="subtle"
					wrapperClasses="max-md:hidden"
				>
					{canEdit ? 'Edit' : 'View'}
				</Button>
				<Dropdown
					items={[
						{
							displayName: 'Connect',
							icon: Plug,
							hide: wide.current,
							action: () => connectModal?.open(row.path)
						},
						{
							displayName: 'Tools',
							icon: Eye,
							hide: wide.current,
							action: () => handlePreviewToolset(row)
						},
						{
							displayName: 'Copy URL',
							icon: ClipboardCopy,
							action: () => copyToClipboard(url)
						},
						{
							displayName: canEdit ? 'Edit' : 'View',
							icon: canEdit ? Pen : Eye,
							hide: wide.current,
							action: () => editorDrawer?.openEdit(row, canEdit)
						},
						{
							displayName: 'Audit logs',
							icon: Eye,
							href: `/audit_logs?resource=${row.path}`
						},
						{
							displayName: 'Share',
							icon: UserPlus,
							disabled: !canEdit,
							action: () => shareModal?.openDrawer(row.path, 'mcp_toolset')
						},
						{
							displayName: 'Delete',
							type: 'delete',
							icon: Trash,
							disabled: !canEdit,
							tooltip: $triggerLock,
							action: () => (pendingDelete = row)
						}
					]}
				/>
			</div>
		</div>

		<div class="w-full flex justify-end items-baseline">
			<div
				class="flex flex-wrap text-2xs font-normal text-secondary gap-1 items-center justify-end truncate pr-2"
			>
				{#if row.edited_by}<div class="truncate">edited by {row.edited_by}</div>{/if}
				<div class="truncate">{row.edited_by ? 'at ' : ''}{displayDate(row.edited_at)}</div>
			</div>
		</div>
	</div>
{/snippet}

{#snippet treeLeaf(item: ItemType, depth: number)}
	{@render serverRow(item as unknown as McpToolset & { marked?: any }, true, depth)}
{/snippet}

<CenteredPage>
	<PageHeader title="MCP servers">
		{#snippet tooltipContent()}
			Each MCP server lets AI clients run the scripts and flows you pick, at its own URL.
			<br />
			If you want to build with MCP, use the
			<a href="#user-settings-mcp" class="underline">Windmill MCP</a> instead.
		{/snippet}
		{#if canCreate}
			<Button
				variant="accent"
				unifiedSize="md"
				startIcon={{ icon: Plus }}
				disabled={!!$triggerLock}
				title={$triggerLock}
				onclick={() => editorDrawer?.openNew()}
			>
				New MCP server
			</Button>
		{/if}
	</PageHeader>
	<NoDirectDeployAlert kind="trigger" onUpdateCanEditStatus={(v) => (canDirectDeploy = v)} />

	<div class="w-full h-full flex flex-col">
		<div class="w-full pb-4 pt-6">
			<input
				type="text"
				placeholder="Search MCP servers"
				bind:value={filter}
				class="search-item"
			/>
			<ListFilters syncQuery bind:selectedFilter={ownerFilter} filters={owners} />

			<div class="flex flex-row flex-wrap items-center justify-end gap-x-4 gap-y-2 mt-2">
				<TreeViewControls {tree} forceExpanded={treeForceExpanded} class="mr-auto" />
				{#if $userStore?.is_super_admin && $userStore.username.includes('@')}
					<Toggle size="xs" bind:checked={filterUserFolders} options={{ right: 'Only f/*' }} />
				{:else if isAdmin}
					<Toggle
						size="xs"
						bind:checked={filterUserFolders}
						options={{ right: `Only u/${$userStore?.username} and f/*` }}
					/>
				{/if}
			</div>
		</div>

		{#if toolsetsError}
			<Alert type="error" title="Failed to load MCP servers" size="xs">
				{toolsetsError}
			</Alert>
		{:else if loadingToolsets}
			{#each new Array(6) as _}
				<Skeleton layout={[[6], 0.4]} />
			{/each}
		{:else if !toolsets.length}
			<div class="flex flex-col gap-3">
				<EmptyState
					icon={Plug}
					title="No MCP servers yet"
					description="An MCP server gives an AI client its own URL, where it can run only the scripts and flows you pick."
					action={canCreate
						? {
								label: 'New MCP server',
								icon: Plus,
								onClick: () => editorDrawer?.openNew(),
								disabled: !!$triggerLock,
								title: $triggerLock
							}
						: undefined}
				/>
				<p class="text-2xs font-normal text-hint">
					To let an AI client write, edit and deploy your own scripts, flows and apps, connect the
					<a href="#user-settings-mcp" class="text-accent hover:underline">Windmill MCP</a> instead.
				</p>
			</div>
		{:else if items?.length}
			{#if tree.treeView}
				<TreeViewRoot
					items={items as unknown as ItemType[]}
					collapseAll={tree.collapseAll}
					isSearching={treeForceExpanded}
					showCode={() => {}}
					leaf={treeLeaf}
				/>
			{:else}
				<div class="border rounded-md divide-y">
					{#each items.slice(0, nbDisplayed) as row (row.path)}
						{@render serverRow(row, false, 0)}
					{/each}
				</div>
			{/if}
		{:else}
			<NoItemFound />
		{/if}
	</div>

	{#if !tree.treeView && items && items.length > 15 && nbDisplayed < items.length}
		<span class="text-xs font-normal text-primary">
			{nbDisplayed} items out of {items.length}
			<button class="ml-4 font-semibold text-emphasis" onclick={() => (nbDisplayed += 30)}>
				load 30 more
			</button>
		</span>
	{/if}
</CenteredPage>

{#if $workspaceStore}
	<McpToolsetEditorDrawer
		bind:this={editorDrawer}
		workspace={$workspaceStore}
		onSaved={() => $workspaceStore && loadToolsets($workspaceStore)}
		onCreated={(p) => connectModal?.open(p, { justCreated: true })}
		onConnect={(p) => connectModal?.open(p)}
	/>
	<McpToolsetConnectModal bind:this={connectModal} workspace={$workspaceStore} />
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
