<script lang="ts">
	import { tick } from 'svelte'
	import { run } from 'svelte/legacy'

	import { goto } from '$lib/navigation'
	import { defaultAppRoute } from '$lib/defaultAppRoute'
	import { page } from '$app/stores'
	import { sendUserToast } from '$lib/toast'
	import { logout, logoutWithRedirect } from '$lib/logoutKit'
	import { UserService, type Workspace, type WorkspaceInvite, WorkspaceService } from '$lib/gen'
	import {
		superadmin,
		devopsRole,
		usersWorkspaceStore,
		userWorkspaces,
		workspaceStore,
		userStore,
		getWorkspaceFromStorage,
		roleCapabilities
	} from '$lib/stores'
	import { Alert, Button, Skeleton } from '$lib/components/common'
	import Toggle from '$lib/components/Toggle.svelte'
	import type AccountSettingsDrawers from '$lib/components/account/AccountSettingsDrawers.svelte'
	import type SuperadminSettings from '$lib/components/SuperadminSettings.svelte'
	import {
		parseAccountSettingsHash,
		type AccountSettingsPanel
	} from '$lib/components/sidebar/settings'
	import { lazyModule } from '$lib/lazyModule.svelte'
	import { usePreloadHome } from '$lib/preloadHome'
	import WindmillIcon from '$lib/components/icons/WindmillIcon.svelte'
	import CenteredModal from '$lib/components/CenteredModal.svelte'
	import { switchWorkspace } from '$lib/storeUtils'
	import {
		GitFork,
		Settings,
		User,
		Search,
		ChevronsDownUp,
		ChevronsUpDown,
		LogOut,
		Logs,
		ServerCog
	} from 'lucide-svelte'
	import { isCloudHosted } from '$lib/cloud'
	import { toRedirectTarget } from '$lib/logoutRedirect'
	import { workspaceCreationAccess, type WorkspaceCreationAccess } from '$lib/workspaceCreation'
	import SimpleCreateWorkspace from '$lib/components/workspaceSettings/SimpleCreateWorkspace.svelte'
	import AnimatedButton from '$lib/components/common/button/AnimatedButton.svelte'
	import { getUserExt } from '$lib/user'
	import { refreshSuperadmin } from '$lib/refreshUser'
	import DeleteWorkspaceModal from '$lib/components/workspace/DeleteWorkspaceModal.svelte'
	import WorkspaceTreeView from '$lib/components/workspace/WorkspaceTreeView.svelte'
	import TextInput from '$lib/components/text_input/TextInput.svelte'
	import type { UserWorkspace } from '$lib/stores'

	let invites: WorkspaceInvite[] = $state([])
	let invitesLoaded = $state(false)
	let list_all_as_super_admin: boolean = $state(false)
	let workspaces: UserWorkspace[] | undefined = $state(undefined)
	let showAllForks: boolean = $state(false)

	// Workspace tree controls
	let workspaceSearchFilter = $state('')
	let workspaceAllExpanded = $state(false)
	let workspaceHasForks = $state(false)
	let workspaceTreeView: WorkspaceTreeView | undefined = $state(undefined)

	let userSettings: AccountSettingsDrawers | undefined = $state()
	let superadminSettings: SuperadminSettings | undefined = $state()
	// The instance settings hold the code editor, several MB.
	const userSettingsModule = lazyModule(
		() => import('$lib/components/account/AccountSettingsDrawers.svelte')
	)
	const superadminSettingsModule = lazyModule(
		() => import('$lib/components/SuperadminSettings.svelte')
	)
	let loadingSettings = $state(false)
	async function loadSettings(module: { load: () => Promise<unknown> }) {
		loadingSettings = true
		try {
			await module.load()
			await tick()
		} finally {
			loadingSettings = false
		}
	}
	async function openUserSettings(panel: AccountSettingsPanel) {
		await loadSettings(userSettingsModule)
		userSettings?.open(panel)
	}
	async function openInstanceSettings() {
		await loadSettings(superadminSettingsModule)
		superadminSettings?.openDrawer()
	}
	usePreloadHome()

	// Sanitized here rather than at each hand-off below: all four send an absolute `rd` to
	// `window.location.href`, which unlike `goto` leaves the origin, and a fourth weaker copy
	// of the check is how one of them gets missed. Absolute targets keep the allowance the
	// OAuth callback uses (`toRedirectTarget`: same origin, `*.windmill.dev`, the hub),
	// since honouring one is why those branches exist. Anything else falls back to '/'.
	let rd = $derived(toRedirectTarget($page.url.searchParams.get('rd')))

	run(() => {
		const panel = parseAccountSettingsHash($page.url.hash)
		if (panel) void openUserSettings(panel)
	})

	async function loadInvites() {
		try {
			invites = await UserService.listWorkspaceInvites()
			invitesLoaded = true
		} catch {}
	}

	// Only the cloud lets a workspace's own admins delete it.
	let archivedWorkspaces: Workspace[] = $state([])
	let deleteWorkspaceModal: DeleteWorkspaceModal | undefined = $state()
	async function loadArchivedWorkspaces() {
		if (!isCloudHosted()) return
		try {
			archivedWorkspaces = await WorkspaceService.listArchivedWorkspaces()
		} catch (e) {
			console.error('Could not list archived workspaces', e)
		}
	}

	async function loadWorkspaces() {
		console.log('loading workspaces', $usersWorkspaceStore)
		if (!$usersWorkspaceStore) {
			try {
				usersWorkspaceStore.set(await WorkspaceService.listUserWorkspaces())
			} catch {}
		}
		if ($usersWorkspaceStore) {
			if (!$workspaceStore) {
				const local = getWorkspaceFromStorage()?.toString()
				switchWorkspace(local)
			}
		} else {
			const url = $page.url
			console.log('logout 1')
			await logoutWithRedirect(url.href.replace(url.origin, ''))
		}
	}

	async function loadWorkspacesAsAdmin() {
		workspaces = (await WorkspaceService.listWorkspacesAsSuperAdmin({ perPage: 1000 })).map((x) => {
			return { ...x, username: 'superadmin', disabled: false }
		})
	}

	function handleListWorkspaces() {
		if (list_all_as_super_admin) {
			loadWorkspacesAsAdmin()
		} else {
			workspaces = $userWorkspaces
		}
	}
	run(() => {
		list_all_as_super_admin != undefined && $userWorkspaces && handleListWorkspaces()
	})

	let allWorkspaces = $derived.by(() => workspaces || [])
	let noWorkspaces = $derived($superadmin && allWorkspaces.length == 0)

	let onlyAdminsWorkspace = $derived(allWorkspaces.length === 1 && allWorkspaces[0].id === 'admins')

	let creationAccess = $state<WorkspaceCreationAccess | undefined>(undefined)
	void workspaceCreationAccess(!!$superadmin).then((access) => (creationAccess = access))
	let createWorkspace = $derived(!!$superadmin || !!creationAccess?.allowed)

	// Forced: this page hands the superadmin their instance settings and the list-all toggle,
	// and stands the picker down entirely for a user who has nothing to pick — so a `false`
	// left over from a logged-out load in this session (see `refreshSuperadmin`) does not just
	// hide a button, it decides what the page is.
	refreshSuperadmin({ force: true })
	loadInvites()
	loadWorkspaces()
	loadArchivedWorkspaces()

	let loading = $state(false)

	// Nothing to pick and nothing to accept: the page's only action is the one button under
	// the empty list, so it *is* that action. Shown as the creation form rather than a page
	// asking you to choose between one thing. Held back until the invites have loaded, or a
	// user with an invite waiting would see a form for a workspace they do not need.
	// Both halves, the way the markup below tests it: `workspaces` is assigned from
	// `$userWorkspaces` by the legacy pre-effect, and that derives to `[]` while
	// `usersWorkspaceStore` is still undefined — so `workspaces !== undefined` alone is true
	// from the first flush of a hard load, with an empty list behind it. Since `showCreate`
	// latches, one such frame would swap a member's picker for the create form until reload.
	// `$derived.by` because a plain `$derived` reading `workspaces` narrows it to `never`
	// here, the same reason `allWorkspaces` is written that way above.
	let workspacesLoaded = $derived.by(
		() => workspaces !== undefined && $usersWorkspaceStore !== undefined
	)
	// Not for a superadmin or devops user: this page is also where they reach the instance
	// settings, the list-all toggle and the instance pages, and standing the picker down takes
	// those away — they have business here besides creating a workspace. `$devopsRole` is truthy
	// for a superadmin too. Waiting for the store to answer rather than reading `!$devopsRole`,
	// which is true while `globalWhoami` is still in flight.
	let nothingToChoose = $derived(
		workspacesLoaded &&
			invitesLoaded &&
			createWorkspace &&
			$devopsRole !== undefined &&
			!$devopsRole &&
			!list_all_as_super_admin &&
			allWorkspaces.length === 0 &&
			invites.length === 0
	)

	/**
	 * Where to go once a workspace exists. `rd` can be absolute — a login flow persists the page
	 * URL it interrupted — and `goto` refuses those, which would strand the caller on its
	 * "Creating …" screen with the workspace already made. Same hand-off every other `rd` path
	 * on this page makes, over the value sanitized where `rd` is derived.
	 */
	function leaveForWorkspace() {
		if (rd?.startsWith('http')) {
			window.location.href = rd
			return
		}
		void goto(rd ?? '/')
	}

	// Once this page has become the create form it stays it, until it navigates away. Creating
	// a workspace refreshes the workspace list, which answers `nothingToChoose` with a no
	// mid-creation — and the form, along with whatever it was showing, would be replaced by the
	// picker for the workspace it had just made.
	let showCreate = $state(false)
	$effect(() => {
		if (nothingToChoose) showCreate = true
		// Except for a superadmin or devops user, whom `nothingToChoose` excludes — so this only
		// ever undoes a latch that should not have happened: one taken on a stale `false` before
		// the forced `refreshSuperadmin` above answered. Without it they would be stuck on the
		// create form, with what they came here for gone with it, until a reload.
		else if ($devopsRole) showCreate = false
	})

	async function speakFriendAndEnterWorkspace(workspaceId: string) {
		loading = true

		// Special handling for admins workspace
		if (workspaceId === 'admins') {
			workspaceStore.set('admins')
			if (rd?.startsWith('http')) {
				window.location.href = rd
				return
			}
			await goto(rd ?? '/')
			loading = false
			return
		}

		// Regular workspace handling
		workspaceStore.set(undefined)
		workspaceStore.set(workspaceId)
		$userStore = await getUserExt($workspaceStore!)
		if (!$roleCapabilities.code) {
			let defaultApp = await WorkspaceService.getWorkspaceDefaultApp({
				workspace: $workspaceStore!
			})
			const defaultAppPage = defaultAppRoute(defaultApp)
			if (defaultAppPage) {
				await goto(defaultAppPage)
			} else {
				if (rd?.startsWith('http')) {
					window.location.href = rd
					return
				}
				await goto(rd ?? '/')
			}
		} else {
			try {
				if (rd?.startsWith('http')) {
					window.location.href = rd
				} else {
					await goto(rd ?? '/')
				}
				console.log('Workspace selected going to ' + (rd ? `rd: ${rd}` : 'home'))
			} catch (e) {
				console.error('Error going to', rd, e)
				window.location.reload()
			}
		}
		loading = false
	}

	function workspaceExpandCollapseAll() {
		workspaceTreeView?.handleExpandCollapseAll()
	}
</script>

{#if $superadmin && superadminSettingsModule.current}
	{@const SuperadminSettings = superadminSettingsModule.current.default}
	<SuperadminSettings bind:this={superadminSettings} />
{/if}

<CenteredModal
	title={showCreate ? 'Create your workspace' : 'Select a workspace'}
	centerVertically={false}
>
	{#snippet subtitleSnippet()}
		<!-- The way out belongs on the line that says who you are, not in a footer as the page's
		     accent action: leaving is not what anyone came here to do. Shown in both states; the
		     picker also carries it in the settings menu below, which the create state hides. -->
		<span class="text-xs text-tertiary">
			Logged in as <span class="text-secondary">{$usersWorkspaceStore?.email}</span>
			·
			<!-- A bare <button> for a link inside the sentence, signed off by design: <Button>
			     cannot sit inline in running text. Inline links take `text-accent`. -->
			<button class="text-accent hover:underline" onclick={() => logout()}>Log out</button>
			{#if showCreate && isCloudHosted()}
				<!-- The settings menu is hidden here, and the profile is where an account is deleted. -->
				·
				<button class="text-accent hover:underline" onclick={() => openUserSettings('profile')}
					>Account</button
				>
			{/if}
		</span>
	{/snippet}
	{@const nonForkInvites = invites.filter((invite) => invite.parent_workspace_id == undefined)}
	<div class="flex flex-col">
		<!-- The picker stands down when it has nothing to offer: no workspace to enter and no
		     invite to accept leaves one action on the page, so the page is that action. -->
		{#if showCreate}
			<SimpleCreateWorkspace onCreated={leaveForWorkspace} />
		{:else}
			<div class="flex flex-row items-center gap-2 justify-between mb-4">
				<h2 class="inline-flex gap-2 text-sm font-semibold text-emphasis flex-shrink-0">
					Workspaces{#if loading}<WindmillIcon spin="fast" />{/if}
				</h2>

				{#if allWorkspaces.length > 1}
					<div class="flex gap-2 items-center">
						<div class="relative text-primary flex-1 max-w-48">
							<TextInput
								inputProps={{
									placeholder: 'Search workspaces...'
								}}
								size="sm"
								bind:value={workspaceSearchFilter}
								class="!pr-8"
							/>
							<Search size={14} class="text-secondary absolute right-2 top-0 mt-2" />
						</div>
						{#if workspaceHasForks}
							<Button
								onClick={() => workspaceExpandCollapseAll?.()}
								title={workspaceAllExpanded ? 'Collapse all' : 'Expand all'}
								startIcon={{ icon: workspaceAllExpanded ? ChevronsDownUp : ChevronsUpDown }}
								size="xs2"
								variant="default"
							>
								{workspaceAllExpanded ? 'Collapse' : 'Expand'}
							</Button>
						{/if}
					</div>
				{/if}
			</div>

			{#if $superadmin}
				<div class="flex justify-end mb-2">
					<Toggle
						bind:checked={list_all_as_super_admin}
						options={{ right: 'List all workspaces as superadmin' }}
						size="xs"
					/>
				</div>
			{/if}

			{#if workspaces && $usersWorkspaceStore}
				{#if workspaces.length == 0}
					<p class="text-xs text-secondary mt-2">
						You are not a member of any workspace yet. Accept an invitation{createWorkspace
							? ' or create your own workspace'
							: ''}.
					</p>
				{:else}
					<WorkspaceTreeView
						workspaces={allWorkspaces}
						onEnterWorkspace={speakFriendAndEnterWorkspace}
						onUnarchive={async (_workspaceId) => {
							if (list_all_as_super_admin) {
								loadWorkspacesAsAdmin()
							} else {
								loadWorkspaces()
							}
						}}
						bind:searchFilter={workspaceSearchFilter}
						bind:allExpanded={workspaceAllExpanded}
						bind:hasForks={workspaceHasForks}
						bind:this={workspaceTreeView}
					/>
				{/if}
			{:else}
				{#each new Array(3) as _, i (i)}
					<Skeleton layout={[[2], 0.5]} />
				{/each}
			{/if}

			{#if createWorkspace}
				<div class="flex flex-row-reverse pt-4 w-full">
					<AnimatedButton
						animate={onlyAdminsWorkspace}
						baseRadius="6px"
						animationDuration="2s"
						marginWidth="2px"
						wrapperClasses="w-full"
					>
						<Button
							unifiedSize="md"
							href="/user/create_workspace{rd ? `?rd=${encodeURIComponent(rd)}` : ''}"
							variant={onlyAdminsWorkspace || noWorkspaces ? 'accent' : 'default'}
							wrapperClasses="w-full"
							>+&nbsp;Create a new workspace
						</Button>
					</AnimatedButton>
				</div>
			{:else if creationAccess?.reason}
				<Alert type="info" title="New workspaces are disabled" class="mt-4">
					<span class="whitespace-pre-line">{creationAccess.reason}</span>
				</Alert>
			{/if}

			{#if invites.length > 0}
				<div class="flex flex-row items-center justify-between mt-8">
					<h2 class="text-sm font-semibold text-emphasis">Invites to join a Workspace</h2>
					{#if workspaces}
						<Toggle
							size="xs"
							bind:checked={showAllForks}
							options={{ right: 'Show workspace forks' }}
						/>
					{/if}
				</div>

				<div class="mt-4"></div>

				{#if nonForkInvites.length == 0}
					<p class="text-xs text-secondary"> You don't have new invites at the moment. </p>
				{/if}

				{#each nonForkInvites as invite}
					<div
						class="w-full mx-auto py-1 px-2 rounded-md border border-border-light
				text-xs mt-1 flex flex-row justify-between items-center"
					>
						<div class="grow">
							<span class="font-mono font-semibold text-emphasis">{invite.workspace_id}</span>
							{#if invite.is_admin}
								<span class="text-xs text-primary">as an admin</span>
							{:else if invite.operator}
								<span class="text-xs text-primary">as an operator</span>
							{/if}
						</div>
						<div class="flex justify-end items-center flex-col sm:flex-row gap-1">
							<Button
								variant="accent"
								size="xs2"
								href="/user/accept_invite?workspace={encodeURIComponent(invite.workspace_id)}{rd
									? `&rd=${encodeURIComponent(rd)}`
									: ''}"
							>
								Accept
							</Button>

							<Button
								variant="subtle"
								size="xs2"
								onClick={async () => {
									await UserService.declineInvite({
										requestBody: { workspace_id: invite.workspace_id }
									})
									sendUserToast(`Declined invite to ${invite.workspace_id}`)
									loadInvites()
								}}
								destructive
							>
								Decline
							</Button>
						</div>
					</div>
				{/each}

				{#if showAllForks}
					{@const allWorkspacesList = workspaces || []}
					{@const filteredInvites = invites.filter((invite) => invite.parent_workspace_id)}

					<div class="mt-4"></div>
					{#if filteredInvites.length == 0}
						<p class="text-xs text-secondary"
							>There are no invites to join the forks of any workspace you're in.</p
						>
					{:else}
						<span class="mb-2 text-xs font-normal text-secondary"
							>Forks of the workspaces you're in</span
						>
					{/if}

					{#each filteredInvites as invite}
						{@const inviteWorkspace = allWorkspacesList.find((w) => w.id === invite.workspace_id)}
						<div
							class="w-full mx-auto py-1 px-2 rounded-md border border-border-light
				text-xs mt-1 flex flex-row justify-between items-center"
						>
							<div class="grow">
								<div class="flex items-center gap-2">
									{#if inviteWorkspace?.parent_workspace_id}
										<GitFork size={12} class="text-secondary flex-shrink-0" />
									{/if}
									<span class="font-mono font-semibold text-emphasis">{invite.workspace_id}</span>
								</div>
								{#if invite.is_admin}
									<span class="text-xs text-primary">as an admin</span>
								{:else if invite.operator}
									<span class="text-xs text-primary">as an operator</span>
								{/if}
								{#if invite.parent_workspace_id}
									<div class="text-secondary text-2xs mt-1">
										Fork of {invite.parent_workspace_id}
									</div>
								{/if}
							</div>
							<div class="flex justify-end items-center flex-col sm:flex-row gap-1">
								<Button
									variant="accent"
									unifiedSize="xs"
									href="/user/accept_invite?workspace={encodeURIComponent(invite.workspace_id)}{rd
										? `&rd=${encodeURIComponent(rd)}`
										: ''}"
								>
									Accept
								</Button>

								<Button
									variant="subtle"
									unifiedSize="xs"
									destructive
									onClick={async () => {
										await UserService.declineInvite({
											requestBody: { workspace_id: invite.workspace_id }
										})
										sendUserToast(`Declined invite to ${invite.workspace_id}`)
										loadInvites()
									}}
								>
									Decline
								</Button>
							</div>
						</div>
					{/each}
				{/if}
			{/if}
		{/if}

		<!-- Outside the picker: a user whose only workspaces are archived gets the create state. -->
		{#if archivedWorkspaces.length > 0}
			<h2 class="text-sm font-semibold text-emphasis mt-8 mb-2">Archived workspaces</h2>
			<!-- Always asks for the ID: archiving clears the flag telling a long-lived dev workspace
			     from a throwaway fork. -->
			{#each archivedWorkspaces as archived (archived.id)}
				<div
					class="w-full py-1 px-2 rounded-md border border-border-light text-xs mt-1 flex flex-row justify-between items-center gap-2"
				>
					<div class="min-w-0 truncate">
						<span class="font-semibold text-emphasis">{archived.name}</span>
						<span class="font-mono text-2xs text-secondary">{archived.id}</span>
					</div>
					<Button
						variant="subtle"
						unifiedSize="xs"
						destructive
						onClick={() =>
							void deleteWorkspaceModal?.open({
								id: archived.id,
								typeId: true,
								isFork: !!archived.parent_workspace_id || archived.id.startsWith('wm-fork-')
							})}
					>
						Delete
					</Button>
				</div>
			{/each}
		{/if}

		<!-- A superadmin reaches these from the `admins` workspace; devops alone grants no
		     workspace, so without this row the role's pages have no way in. -->
		{#if !showCreate && $devopsRole && !$superadmin}
			<h2 class="text-sm font-semibold text-emphasis mt-10 mb-2">Instance</h2>
			<div class="flex items-center flex-wrap gap-2">
				<Button variant="default" unifiedSize="sm" href="/workers" startIcon={{ icon: ServerCog }}>
					Workers
				</Button>
				<Button variant="default" unifiedSize="sm" href="/service_logs" startIcon={{ icon: Logs }}>
					Service logs
				</Button>
			</div>
		{/if}

		<!-- Settings are for someone who lives here; a user with no workspace yet has one thing
		     to do, so this row stands down for the create state. Logging out is in this menu as
		     well as on the subtitle line, which is the only one of the two the create state has. -->
		{#if !showCreate}
			<div class="flex items-center mt-10 flex-wrap gap-2">
				{#if $superadmin}
					<Button
						variant="default"
						unifiedSize="sm"
						onClick={openInstanceSettings}
						loading={loadingSettings}
						startIcon={{ icon: Settings }}
						dropdownItems={[
							{
								label: 'User settings',
								onClick: () => openUserSettings('profile'),
								icon: User
							},
							{ label: 'Log out', onClick: () => logout(), icon: LogOut }
						]}
					>
						Instance settings
					</Button>
				{:else}
					<Button
						variant="default"
						unifiedSize="sm"
						onClick={() => openUserSettings('profile')}
						loading={loadingSettings}
						startIcon={{ icon: Settings }}
						dropdownItems={[{ label: 'Log out', onClick: () => logout(), icon: LogOut }]}
					>
						User settings
					</Button>
				{/if}
			</div>
		{/if}
	</div>
</CenteredModal>
<DeleteWorkspaceModal bind:this={deleteWorkspaceModal} onDeleted={loadArchivedWorkspaces} />
<!-- <div class="center-center min-h-screen p-4">
	<div
		class="border rounded-md shadow-md bg-white w-full max-w-[640px] p-4 sm:py-8 sm:px-10 mb-6 md:mb-20"
	>
		<h1 class="text-center mb-2">Select a workspace</h1>
		<p class="text-center font-semibold text-primary text-xs mb-10">
			Logged in as {$usersWorkspaceStore?.email}
		</p>
	</div>
</div> -->
{#if userSettingsModule.current}
	{@const AccountSettingsDrawers = userSettingsModule.current.default}
	<AccountSettingsDrawers bind:this={userSettings} />
{/if}
