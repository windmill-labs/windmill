<script lang="ts">
	import Dropdown from '$lib/components/DropdownV2.svelte'
	import type MoveDrawer from '$lib/components/MoveDrawer.svelte'
	import SharedBadge from '$lib/components/SharedBadge.svelte'
	import DraftBadge from '$lib/components/DraftBadge.svelte'
	import type ShareModal from '$lib/components/ShareModal.svelte'
	import { AppService, type ListableApp } from '$lib/gen'
	import { roleCapabilities, userStore, userWorkspaces, workspaceStore } from '$lib/stores'
	import { roleCanAuthor } from '$lib/editRights'
	import { UserDraftDbSyncer } from '$lib/userDraftDbSyncer.svelte'
	import { createEventDispatcher } from 'svelte'
	import Button from '../button/Button.svelte'
	import Row from './Row.svelte'
	import RowIcon from './RowIcon.svelte'
	import AppIconBadge from '$lib/components/apps/AppIconBadge.svelte'
	import { asAppIcon } from '$lib/components/apps/appIcon'
	import { selectMenuItems, type RowSelection } from './rowSelection'
	import RowLabels from './RowLabels.svelte'
	import AskAiRowButton from './AskAiRowButton.svelte'
	import Badge from '../badge/Badge.svelte'
	import {
		ExternalLink,
		Eye,
		File,
		FileJson,
		FolderOpen,
		GitFork,
		ChevronUpSquare,
		History,
		Pen,
		UserPlus,
		Trash,
		Copy
	} from 'lucide-svelte'
	import { goto as gotoUrl } from '$app/navigation'
	import { page } from '$app/state'
	import type DeployWorkspaceDrawer from '$lib/components/DeployWorkspaceDrawer.svelte'
	import { copyToClipboard } from '$lib/utils'
	import AppDeploymentHistory from '$lib/components/apps/editor/AppDeploymentHistory.svelte'
	import { isDeployable } from '$lib/utils_deployable'
	import { cachedDeployUiSettings, warmDeployUiSettings } from '$lib/components/home/deploy_ui'
	import { menuGroups } from './menuGroups'
	import { editInForkAllowed, editInForkLabel, onEditInForkClick } from '$lib/utils/editInFork'
	import EditInForkButton from './EditInForkButton.svelte'
	import { isCloudHosted } from '$lib/cloud'

	interface Props {
		app: ListableApp & { draft_only?: boolean; canWrite: boolean }
		marked: string | undefined
		shareModal: ShareModal
		moveDrawer: MoveDrawer
		deploymentDrawer: DeployWorkspaceDrawer
		deleteConfirmedCallback: (() => void) | undefined
		depth?: number
		menuOpen?: boolean
		showEditButton?: boolean
		keyboardSelected?: boolean
		rowSelection?: RowSelection
	}

	let {
		app,
		marked,
		shareModal,
		moveDrawer,
		deploymentDrawer,
		deleteConfirmedCallback = $bindable(),
		depth = 0,
		menuOpen = $bindable(false),
		showEditButton = $bindable(true),
		keyboardSelected = false,
		rowSelection = undefined
	}: Props = $props()

	const dispatch = createEventDispatcher()
	const appIcon = $derived(asAppIcon(app.icon))

	warmDeployUiSettings()
	// A compose-only app role authors full-code apps, never low-code ones.
	const canAuthorApp = $derived(roleCanAuthor(app.raw_app ? 'raw_app' : 'app', $roleCapabilities))
	const fullApps = $derived($roleCapabilities.apps === 'full')

	let appExport: { open: (path: string, rawApp?: boolean) => void } | undefined = $state(undefined)
	let appDeploymentHistory: AppDeploymentHistory | undefined = $state(undefined)

	async function loadAppJson() {
		// Thread the row's `raw_app` flag so the JSON drawer's backend
		// fetch picks the right draft kind on draft-only items (no
		// deployed row to read the kind from server-side).
		appExport?.open(app.path, !!app.raw_app)
	}

	async function deleteApp(path: string): Promise<void> {
		// Draft-only items have no deployed row — the regular route would
		// 404. Route the delete through the syncer instead; the `app` vs
		// `raw_app` choice mirrors the row's own `raw_app` flag.
		if (app.draft_only) {
			await UserDraftDbSyncer.save({
				workspace: $workspaceStore ?? '',
				itemKind: app.raw_app ? 'raw_app' : 'app',
				path,
				value: null,
				immediate: true
			})
		} else {
			await AppService.deleteApp({ workspace: $workspaceStore ?? '', path })
		}
	}
</script>

{#if menuOpen}
	{#await import('$lib/components/apps/editor/AppJsonEditor.svelte') then Module}
		<Module.default on:change bind:this={appExport} />
	{/await}
	<AppDeploymentHistory bind:this={appDeploymentHistory} appPath={app.path} />
{/if}

{#snippet appIconBadge()}
	{#if appIcon}
		<AppIconBadge
			icon={appIcon}
			workspace={app.workspace_id ?? $workspaceStore ?? ''}
			path={app.path}
		>
			{#snippet fallback()}<RowIcon kind="app" />{/snippet}
		</AppIconBadge>
	{/if}
{/snippet}

<Row
	href={app.draft_only
		? `/apps${app.raw_app ? '_raw' : ''}/edit/${app.path}`
		: `/apps${app.raw_app ? '_raw' : ''}/get/${app.path}`}
	kind="app"
	icon={appIcon ? appIconBadge : undefined}
	{keyboardSelected}
	{marked}
	path={(app as any).draft_path ?? app.path}
	summary={app.is_draft ? `${app.summary || (app as any).draft_path || app.path}*` : app.summary}
	workspaceId={app.workspace_id ?? $workspaceStore ?? ''}
	canFavorite={!app.draft_only}
	{depth}
	{rowSelection}
>
	{#snippet badges()}
		{#if app.execution_mode == 'anonymous'}
			<Badge small icon={{ icon: Eye }}>Public</Badge>
		{/if}
		{#if app.raw_app}
			<Badge small icon={{ icon: FileJson }}>Raw</Badge>
		{/if}
		<SharedBadge canWrite={app.canWrite} extraPerms={app.extra_perms} />
		<RowLabels labels={app.labels} inherited={app.inherited_labels} />
		<DraftBadge
			is_draft={app.is_draft}
			draft_only={app.draft_only}
			draft_users={app.draft_users}
			currentUsername={$userStore?.username}
			workspace={$workspaceStore ?? undefined}
			itemKind={app.raw_app ? 'raw_app' : 'app'}
			path={app.path}
			onMigrated={() => dispatch('change')}
		/>
	{/snippet}
	{#snippet actions()}
		<span class="hidden md:inline-flex">
			<AskAiRowButton kind="app" path={app.path} summary={app.summary} rawApp={!!app.raw_app} />
			{#if showEditButton && app.canWrite}
				<div>
					<Button
						aiId={`edit-app-button-${app.summary?.length > 0 ? app.summary : app.path}`}
						aiDescription={`Edits the app ${app.summary?.length > 0 ? app.summary : app.path}`}
						variant="subtle"
						unifiedSize="sm"
						startIcon={{ icon: Pen }}
						href="/apps{app.raw_app ? '_raw' : ''}/edit/{app.path}"
					>
						Edit
					</Button>
				</div>
			{/if}
			{#if $roleCapabilities.code && !isCloudHosted() && editInForkAllowed($workspaceStore, $userWorkspaces) && (!showEditButton || !app.canWrite)}
				<EditInForkButton itemType={app.raw_app ? 'raw_app' : 'app'} path={app.path} />
			{/if}
		</span>
		<Dropdown
			size="sm"
			aiId={`app-row-dropdown-${app.summary?.length > 0 ? app.summary : app.path}`}
			aiDescription={`Open dropdown for app ${app.summary?.length > 0 ? app.summary : app.path} options`}
			items={() => {
				let { draft_only, canWrite, summary, execution_mode, path } = app

				const canEdit = canWrite && showEditButton
				if (draft_only) {
					return menuGroups(
						selectMenuItems(rowSelection),
						[
							{
								displayName: fullApps ? 'View/Edit JSON' : 'View JSON',
								icon: File,
								action: () => {
									loadAppJson()
								}
							},
							{
								displayName: 'Move/Rename',
								icon: FolderOpen,
								action: () => {
									// Addressed by the generated path its draft row sits at, but
									// named by the path typed in the editor.
									moveDrawer.openDrawer((app as any).draft_path ?? path, summary, 'app', {
										storagePath: path,
										rawApp: !!app.raw_app
									})
								},
								disabled: !showEditButton,
								hide: !fullApps
							}
						],
						[
							{
								displayName: 'Delete',
								icon: Trash,
								action: async (event) => {
									// TODO
									// @ts-ignore
									if (event?.shiftKey) {
										await deleteApp(path)
										dispatch('change')
									} else {
										deleteConfirmedCallback = async () => {
											await deleteApp(path)
											dispatch('change')
										}
									}
								},
								type: 'delete',
								// A draft-only row is always the authed user's own draft (the
								// list endpoint only surfaces own/legacy draft-only rows), so
								// discarding it never requires write permission on the path. The server
								// lets one's own draft go without authoring rights; only a legacy one needs them.
								disabled: !showEditButton,
								hide:
									!canAuthorApp &&
									app.draft_users?.length === 1 &&
									app.draft_users[0]?.username == null
							}
						]
					)
				}
				return menuGroups(
					selectMenuItems(rowSelection),
					[
						{
							displayName: fullApps ? 'View/Edit JSON' : 'View JSON',
							icon: FileJson,
							action: () => {
								loadAppJson()
							}
						},
						{
							displayName: 'Go to public page',
							icon: ExternalLink,
							action: async () => {
								let secretUrl = await AppService.getPublicSecretOfApp({
									workspace: $workspaceStore ?? '',
									path
								})
								let url =
									page.url.protocol +
									'//' +
									`${page.url.hostname}/public/${$workspaceStore}/${secretUrl}`
								gotoUrl(url)
							},
							hide: execution_mode != 'anonymous'
						},
						{
							displayName: 'Versions',
							icon: History,
							action: () => appDeploymentHistory?.open(),
							hide: !canAuthorApp
						}
					],
					[
						{
							displayName: 'Duplicate/Fork',
							icon: GitFork,
							href: `/apps${app.raw_app ? '_raw' : ''}/add?template=${path}`,
							disabled: !showEditButton,
							hide: !fullApps
						},
						{
							displayName: editInForkLabel($workspaceStore, $userWorkspaces),
							icon: Pen,
							// No `href`: the handler resolves the destination asynchronously, and a melt
							// menu item's anchor navigates before a delegated onclick can preventDefault it.
							action: (e) => onEditInForkClick(e, app.raw_app ? 'raw_app' : 'app', path),
							hide:
								!$roleCapabilities.code ||
								isCloudHosted() ||
								!editInForkAllowed($workspaceStore, $userWorkspaces)
						},
						{
							displayName: 'Copy path',
							icon: Copy,
							action: () => {
								copyToClipboard(path)
							}
						}
					],
					[
						{
							displayName: 'Move/Rename',
							icon: FolderOpen,
							action: () => {
								moveDrawer.openDrawer(path, summary, 'app')
							},
							disabled: !canEdit,
							hide: !fullApps
						},
						{
							displayName: 'Share',
							icon: UserPlus,
							action: () => {
								shareModal.openDrawer && shareModal.openDrawer(path, 'app')
							},
							hide: !canAuthorApp
						},
						{
							displayName: 'Deploy to staging/prod',
							icon: ChevronUpSquare,
							action: () => {
								deploymentDrawer.openDrawer(path, 'app')
							},
							hide: !fullApps || !isDeployable('app', path, cachedDeployUiSettings())
						}
					],
					[
						{
							displayName: 'Delete',
							icon: Trash,
							action: async (event) => {
								// TODO
								// @ts-ignore
								if (event?.shiftKey) {
									await deleteApp(path)
									dispatch('change')
								} else {
									deleteConfirmedCallback = async () => {
										await deleteApp(path)
										dispatch('change')
									}
								}
							},
							type: 'delete',
							disabled: !canEdit,
							hide: !canAuthorApp
						}
					]
				)
			}}
			on:open={() => {
				menuOpen = true
			}}
		/>
	{/snippet}
</Row>
