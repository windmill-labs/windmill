<script lang="ts">
	import type { Folder } from '$lib/gen'
	import LabelBadge from '$lib/components/labels/LabelBadge.svelte'
	import { labelCache, labelWithGroup } from '$lib/components/labels/labelStore'
	import { FolderService } from '$lib/gen'

	import CenteredPage from '$lib/components/CenteredPage.svelte'
	import Dropdown from '$lib/components/DropdownV2.svelte'
	import FolderEditorDrawer from '$lib/components/FolderEditorDrawer.svelte'
	import PageHeader from '$lib/components/PageHeader.svelte'
	import { userStore, workspaceStore, roleCapabilities } from '$lib/stores'
	import { Button, Drawer, DrawerContent, EmptyState, Skeleton } from '$lib/components/common'
	import FolderInfo from '$lib/components/FolderInfo.svelte'
	import FolderUsageInfo from '$lib/components/FolderUsageInfo.svelte'
	import { sendUserToast } from '$lib/utils'
	import { latestRequest } from '$lib/utils/latestRequest'
	import DataTable from '$lib/components/table/DataTable.svelte'
	import Cell from '$lib/components/table/Cell.svelte'
	import { Pen, Trash, Plus, UploadCloud, FolderOpen, Users } from 'lucide-svelte'
	import DeployToHub from '$lib/components/workspaceSettings/DeployToHub.svelte'
	import Head from '$lib/components/table/Head.svelte'
	import Row from '$lib/components/table/Row.svelte'
	import Badge from '$lib/components/common/badge/Badge.svelte'
	import { untrack } from 'svelte'
	import { page } from '$app/stores'
	import { DEMO_RESTRICTION_HINT, isDemoWorkspaceRestricted } from '$lib/cloud'

	let restricted = $derived(
		isDemoWorkspaceRestricted($workspaceStore, $userStore?.is_admin, $userStore?.is_super_admin)
	)

	let folders: Folder[] | undefined = $state(undefined)
	let folderEditorDrawer: FolderEditorDrawer | undefined = $state()
	let hubDrawer: Drawer | undefined = $state()
	let publishFolderName: string = $state('')

	const folderLoads = latestRequest()
	async function loadFolders(): Promise<void> {
		const isLatest = folderLoads.start()
		const result = await FolderService.listFolders({ workspace: $workspaceStore! })
		if (!isLatest()) return
		folders = result
	}

	function onFolderSaved(name: string, created: boolean) {
		if (created) {
			// The creator owns the new folder; the server only resends these on the next whoami.
			$userStore?.folders.push(name)
			$userStore?.folders_owners.push(name)
		}
		// Returned, not fired: the drawer reports a failed reload, and it can only see one
		// through the promise this hands back.
		return loadFolders()
	}

	$effect(() => {
		if ($workspaceStore) {
			untrack(() => {
				loadFolders()
			})
		}
	})

	// Deep link: #f/<name> opens that folder's drawer. The `f/` prefix keeps it apart from
	// global drawer hashes like #superadmin-settings, which a bare folder name could collide with.
	let handledHash = ''
	$effect(() => {
		const hash = $page.url.hash
		if (!hash.startsWith('#f/')) {
			handledHash = ''
			return
		}
		if (hash === handledHash || !folderEditorDrawer) return
		handledHash = hash
		folderEditorDrawer.initEdit(decodeURIComponent(hash.slice(3)))
	})

	function computeMembers(owners: string[], extra_perms: Record<string, any>) {
		const members = new Set(owners)
		for (const [user, _] of Object.entries(extra_perms)) {
			members.add(user)
		}
		return Array.from(members)
	}
</script>

{#snippet newFolderButton(label: string, variant: 'accent' | 'default')}
	<Button
		{variant}
		unifiedSize="md"
		startIcon={{ icon: Plus }}
		on:click={() => folderEditorDrawer?.initNew()}
	>
		{label}
	</Button>
{/snippet}

<FolderEditorDrawer bind:this={folderEditorDrawer} onSaved={onFolderSaved} />

<Drawer bind:this={hubDrawer} size="1100px">
	<DrawerContent
		title="Publish {publishFolderName} to Hub"
		on:close={() => {
			hubDrawer?.closeDrawer()
			publishFolderName = ''
		}}
	>
		{#if publishFolderName}
			{#key publishFolderName}
				<DeployToHub folder={publishFolderName} />
			{/key}
		{/if}
	</DrawerContent>
</Drawer>

{#if $workspaceStore && !$roleCapabilities.visibility.folders}
	<div class="bg-red-100 border-l-4 border-red-600 text-orange-700 p-4 m-4 mt-12" role="alert">
		<p class="font-bold">Unauthorized</p>
		<p>Page not available for your role</p>
	</div>
{:else}
	<CenteredPage>
		<PageHeader
			title="Folders"
			tooltip="Folders allow to group items such as scripts/flows/resources/schedule together and to grant homogenous RBAC permissions to groups and individual users towards them."
			documentationLink="https://www.windmill.dev/docs/core_concepts/groups_and_folders"
		>
			<div class="flex flex-row gap-2">
				{#if $roleCapabilities.visibility.groups}
					<Button variant="default" unifiedSize="md" href="/groups" startIcon={{ icon: Users }}>
						Groups
					</Button>
				{/if}
				{#if restricted}
					<Button
						variant="accent"
						unifiedSize="md"
						startIcon={{ icon: Plus }}
						disabled
						title={DEMO_RESTRICTION_HINT}
					>
						New folder
					</Button>
				{:else}
					{@render newFolderButton('New folder', 'accent')}
				{/if}
			</div>
		</PageHeader>

		<div class="relative mb-20 pt-8">
			{#if folders?.length === 0}
				<EmptyState
					icon={FolderOpen}
					title="No folders yet"
					description="Folders are how you grant permissions: make a user or group viewer, writer or admin on a folder and that access applies to every script, flow, app, resource and schedule inside it."
				>
					{#if !restricted}
						{@render newFolderButton('Add a folder', 'default')}
					{/if}
				</EmptyState>
			{:else}
				<DataTable>
					<Head>
						<tr>
							<Cell head first>Name</Cell>
							<Cell head>Labels</Cell>
							<Cell head class="w-20">Scripts</Cell>
							<Cell head class="w-20">Flows</Cell>
							<Cell head class="w-20">Apps</Cell>
							<Cell head class="w-20">Agents</Cell>
							<Cell head class="w-20">Schedules</Cell>
							<Cell head class="w-20">Variables</Cell>
							<Cell head class="w-20">Resources</Cell>
							<Cell head class="w-20">Members</Cell>
							<Cell head last actions>Actions</Cell>
						</tr>
					</Head>
					<tbody class="divide-y">
						{#if folders === undefined}
							{#each new Array(4) as _}
								<tr>
									<td colspan="11">
										<Skeleton layout={[[2]]} />
									</td>
								</tr>
							{/each}
						{:else}
							{#each folders as { name, extra_perms, owners, summary, labels } (name)}
								{@const canWrite =
									$userStore != undefined &&
									($userStore.is_admin ||
										$userStore.is_super_admin ||
										$userStore.folders_owners.includes(name))}
								<Row hoverable on:click={() => folderEditorDrawer?.initEdit(name)}>
									<Cell first>
										<span class="text-emphasis text-xs font-semibold">{name}</span>
										{#if summary}
											<br />
											<span class="text-2xs font-normal text-secondary">{summary}</span>
										{/if}
									</Cell>
									<Cell>
										{#if labels?.length}
											<div class="flex items-center gap-0.5">
												{#each labels.slice(0, 3) as label}
													<LabelBadge {label} workspace={$workspaceStore} />
												{/each}
												{#if labels.length > 3}
													<Badge
														color="blue"
														small
														class="px-1"
														title={labels
															.slice(3)
															.map(
																(l) => 'Label: ' + labelWithGroup($labelCache, $workspaceStore, l)
															)
															.join('\n')}>+{labels.length - 3}</Badge
													>
												{/if}
											</div>
										{/if}
									</Cell>
									<FolderUsageInfo {name} tabular />

									<Cell><FolderInfo members={computeMembers(owners, extra_perms)} /></Cell>
									<Cell last actions shouldStopPropagation>
										<Dropdown
											items={[
												{
													displayName: 'Manage folder',
													icon: Pen,
													disabled: !canWrite,
													action: () => folderEditorDrawer?.initEdit(name)
												},
												{
													displayName: 'Publish to Hub',
													icon: UploadCloud,
													disabled: !($userStore?.is_admin || $userStore?.is_super_admin),
													action: () => {
														publishFolderName = name
														hubDrawer?.openDrawer()
													}
												},
												{
													displayName: `Delete${canWrite ? '' : ' (require owner permissions)'}`,
													icon: Trash,
													type: 'delete',
													disabled: !canWrite,
													action: async () => {
														try {
															await FolderService.deleteFolder({
																workspace: $workspaceStore ?? '',
																name
															})
															folders = folders?.filter((f) => f.name !== name)
														} catch (e) {
															sendUserToast(e.body, true)
															loadFolders()
														}
													}
												}
											]}
										/>
									</Cell>
								</Row>
							{/each}
						{/if}
					</tbody>
				</DataTable>
			{/if}
		</div>
	</CenteredPage>
{/if}
