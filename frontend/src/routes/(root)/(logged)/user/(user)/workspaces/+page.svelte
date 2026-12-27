<script lang="ts">
	import { untrack } from 'svelte'
	import { run } from 'svelte/legacy'
	import { resource } from 'runed'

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
		roleCapabilities,
		NON_MEMBER_USERNAME
	} from '$lib/stores'
	import { Button, Skeleton } from '$lib/components/common'
	import AccountSettingsDrawers from '$lib/components/account/AccountSettingsDrawers.svelte'
	import SuperadminSettings from '$lib/components/SuperadminSettings.svelte'
	import WindmillIcon from '$lib/components/icons/WindmillIcon.svelte'
	import CenteredModal from '$lib/components/CenteredModal.svelte'
	import { switchWorkspace } from '$lib/storeUtils'
	import {
		Building,
		GitFork,
		Settings,
		User,
		LogOut,
		Logs,
		Mail,
		Plus,
		ServerCog
	} from 'lucide-svelte'
	import { isCloudHosted } from '$lib/cloud'
	import { toRedirectTarget } from '$lib/logoutRedirect'
	import { canCreateWorkspace } from '$lib/workspaceCreation'
	import SimpleCreateWorkspace from '$lib/components/workspaceSettings/SimpleCreateWorkspace.svelte'
	import AnimatedButton from '$lib/components/common/button/AnimatedButton.svelte'
	import { getUserExt } from '$lib/user'
	import { refreshSuperadmin } from '$lib/refreshUser'
	import WorkspaceTreeView from '$lib/components/workspace/WorkspaceTreeView.svelte'
	import { reconcileAfterWorkspaceChange } from '$lib/components/sessions/sessionState.svelte'
	import type { UserWorkspace } from '$lib/stores'

	let invites: WorkspaceInvite[] = $state([])
	let invitesLoaded = $state(false)
	// A superadmin's view of the whole instance, for the workspaces they are not a member of and
	// the archived ones. Keyed on the store, not chained on this page's `refreshSuperadmin`: the
	// layout's own call cancels that one before it answers.
	const instanceWorkspaces = resource(
		() => $superadmin,
		async (admin): Promise<Workspace[] | undefined> =>
			admin ? await WorkspaceService.listWorkspacesAsSuperAdmin({ perPage: 1000 }) : undefined
	)

	let userSettings: AccountSettingsDrawers | undefined = $state()
	let superadminSettings: SuperadminSettings | undefined = $state()

	// Sanitized here rather than at each hand-off below: all four send an absolute `rd` to
	// `window.location.href`, which unlike `goto` leaves the origin, and a fourth weaker copy
	// of the check is how one of them gets missed. Absolute targets keep the allowance the
	// OAuth callback uses (`toRedirectTarget`: same origin, `*.windmill.dev`, the hub),
	// since honouring one is why those branches exist. Anything else falls back to '/'.
	let rd = $derived(toRedirectTarget($page.url.searchParams.get('rd')))

	run(() => {
		userSettings?.openFromHash($page.url.hash)
	})

	async function loadInvites() {
		try {
			invites = await UserService.listWorkspaceInvites()
			invitesLoaded = true
		} catch {}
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

	// `userWorkspaces` derives to `[]` while `usersWorkspaceStore` is still undefined, so the
	// list counts as loaded only once the store has answered.
	let allWorkspaces = $derived($userWorkspaces)
	let workspacesLoaded = $derived($usersWorkspaceStore !== undefined)
	// The memberships alone: `userWorkspaces` also holds the workspace a superadmin is visiting
	// without being a member, and its parent, which this page lists under "Not a member".
	let memberWorkspaces = $derived($usersWorkspaceStore?.workspaces ?? [])
	// The `admins` workspace has its own button, next to the instance settings.
	let listedWorkspaces = $derived(
		$superadmin ? memberWorkspaces.filter((w) => w.id !== 'admins') : memberWorkspaces
	)
	let noWorkspaces = $derived($superadmin && allWorkspaces.length == 0)

	let onlyAdminsWorkspace = $derived(allWorkspaces.length === 1 && allWorkspaces[0].id === 'admins')

	function asListed(w: Workspace): UserWorkspace {
		return { ...w, username: NON_MEMBER_USERNAME, disabled: false }
	}
	let memberIds = $derived(new Set(memberWorkspaces.map((w) => w.id)))
	let otherWorkspaces = $derived(
		(instanceWorkspaces.current ?? [])
			.filter((w) => !w.deleted && w.id !== 'admins' && !memberIds.has(w.id))
			.map(asListed)
	)
	let archivedWorkspaces = $derived(
		(instanceWorkspaces.current ?? []).filter((w) => w.deleted && w.id !== 'admins').map(asListed)
	)

	async function getCreateWorkspaceRequireSuperadmin() {
		createWorkspace = await canCreateWorkspace(false)
	}

	let createWorkspace = $state($superadmin || isCloudHosted())

	run(() => {
		if ($superadmin) {
			createWorkspace = true
		}
	})

	if (!untrack(() => createWorkspace)) {
		getCreateWorkspaceRequireSuperadmin()
	}

	// Forced: this page hands the superadmin their instance settings and the instance's other
	// workspaces, and stands the picker down entirely for a user who has nothing to pick — so a
	// `false` left over from a logged-out load in this session (see `refreshSuperadmin`) does not
	// just hide a button, it decides what the page is.
	refreshSuperadmin({ force: true })
	loadInvites()
	loadWorkspaces()

	let loading = $state(false)

	// Nothing to pick and nothing to accept: the page's only action is the one button under
	// the empty list, so it *is* that action. Shown as the creation form rather than a page
	// asking you to choose between one thing. Held back until the invites have loaded, or a
	// user with an invite waiting would see a form for a workspace they do not need. Held back
	// until the workspace list has answered too: since `showCreate` latches, one frame of the
	// empty list `userWorkspaces` derives before that would swap a member's picker for the
	// create form until reload.
	// Not for a superadmin or devops user: this page is also where they reach the instance
	// settings, the instance's other workspaces and the instance pages, and standing the picker
	// down takes those away — they have business here besides creating a workspace.
	// `$devopsRole` is truthy for a superadmin too. Waiting for the store to answer rather than
	// reading `!$devopsRole`, which is true while `globalWhoami` is still in flight.
	let nothingToChoose = $derived(
		workspacesLoaded &&
			invitesLoaded &&
			createWorkspace &&
			$devopsRole !== undefined &&
			!$devopsRole &&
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

	async function restoreWorkspace(workspaceId: string) {
		try {
			await WorkspaceService.unarchiveWorkspace({ workspace: workspaceId })
		} catch (e) {
			sendUserToast(`Could not restore ${workspaceId}: ${(e as any)?.body ?? e}`, true)
			return
		}
		sendUserToast(`Restored ${workspaceId}`)
		// The reconcile refreshes the membership list itself, then brings back the sessions
		// archived along with this workspace.
		await Promise.all([instanceWorkspaces.refetch(), reconcileAfterWorkspaceChange()])
	}

	function inviteRole(invite: WorkspaceInvite): string {
		if (invite.is_admin) return 'admin'
		return invite.role ?? (invite.operator ? 'operator' : 'developer')
	}

	async function declineInvite(invite: WorkspaceInvite) {
		await UserService.declineInvite({
			requestBody: { workspace_id: invite.workspace_id }
		})
		sendUserToast(`Declined invite to ${invite.workspace_id}`)
		loadInvites()
	}
</script>

{#if $superadmin}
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
		</span>
	{/snippet}
	<div class="flex flex-col">
		<!-- The picker stands down when it has nothing to offer: no workspace to enter and no
		     invite to accept leaves one action on the page, so the page is that action. -->
		{#if showCreate}
			<SimpleCreateWorkspace onCreated={leaveForWorkspace} />
		{:else}
			<div class="flex flex-row items-center gap-2 justify-between mb-3">
				<h2 class="inline-flex items-center gap-2 text-sm font-semibold text-emphasis">
					Workspaces
					{#if workspacesLoaded}
						<span class="text-xs font-normal text-secondary">{listedWorkspaces.length}</span>
					{/if}
					{#if loading}<WindmillIcon spin="fast" />{/if}
				</h2>
				{#if createWorkspace}
					<AnimatedButton
						animate={onlyAdminsWorkspace}
						baseRadius="6px"
						animationDuration="2s"
						marginWidth="2px"
					>
						<Button
							unifiedSize="sm"
							href="/user/create_workspace{rd ? `?rd=${encodeURIComponent(rd)}` : ''}"
							variant={onlyAdminsWorkspace || noWorkspaces ? 'accent' : 'default'}
							startIcon={{ icon: Plus }}
						>
							New workspace
						</Button>
					</AnimatedButton>
				{/if}
			</div>

			<!-- Above the list: with every workspace listed, an invitation under it would be pages
			     away, and someone invited is often here for the first time. -->
			{#if invites.length > 0}
				<div class="flex flex-col">
					<div class="px-3 pt-2 pb-1 text-xs text-secondary">
						Invitations&nbsp;· {invites.length}
					</div>
					{#each invites as invite (invite.workspace_id)}
						<div class="flex items-center gap-2 min-w-0 rounded-md px-3 py-1">
							<div class="p-1 shrink-0 text-tertiary">
								{#if invite.parent_workspace_id}
									<GitFork size={14} />
								{:else}
									<Mail size={14} />
								{/if}
							</div>
							<span class="truncate text-xs text-primary">{invite.workspace_id}</span>
							<span class="shrink-0 text-xs text-secondary">as {inviteRole(invite)}</span>
							{#if invite.parent_workspace_id}
								<span class="truncate text-xs text-secondary">
									fork of {invite.parent_workspace_id}
								</span>
							{/if}
							<div class="ml-auto flex items-center gap-1 shrink-0">
								<Button variant="subtle" unifiedSize="sm" onClick={() => declineInvite(invite)}>
									Decline
								</Button>
								<Button
									variant="default"
									unifiedSize="sm"
									href="/user/accept_invite?workspace={encodeURIComponent(invite.workspace_id)}{rd
										? `&rd=${encodeURIComponent(rd)}`
										: ''}"
								>
									Accept
								</Button>
							</div>
						</div>
					{/each}
				</div>
				<div class="my-2 border-t border-border-light" role="separator"></div>
			{/if}

			{#if workspacesLoaded}
				{#if listedWorkspaces.length == 0}
					<p class="px-3 py-1.5 text-xs text-secondary">
						You are not a member of any workspace yet.
						{#if invites.length > 0}
							Accept an invitation above{#if createWorkspace}, or create a new workspace{/if}.
						{:else if createWorkspace}
							Create a new workspace to start.
						{/if}
					</p>
				{/if}
				{#if listedWorkspaces.length > 0 || $superadmin}
					<WorkspaceTreeView
						workspaces={listedWorkspaces}
						onEnterWorkspace={speakFriendAndEnterWorkspace}
						{otherWorkspaces}
						{archivedWorkspaces}
						onRestore={$superadmin ? restoreWorkspace : undefined}
						autofocus
					/>
				{/if}
			{:else}
				{#each new Array(3) as _, i (i)}
					<Skeleton layout={[[2], 0.5]} />
				{/each}
			{/if}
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
			<div class="flex items-center mt-6 pt-4 border-t border-border-light flex-wrap gap-2">
				{#if $superadmin}
					<Button
						variant="default"
						unifiedSize="sm"
						onClick={() => speakFriendAndEnterWorkspace('admins')}
						startIcon={{ icon: Building }}
					>
						Admins workspace
					</Button>
					<Button
						variant="default"
						unifiedSize="sm"
						onClick={superadminSettings?.openDrawer}
						startIcon={{ icon: Settings }}
						dropdownItems={[
							{
								label: 'User settings',
								onClick: () => userSettings?.open('profile'),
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
						onClick={() => userSettings?.open('profile')}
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
<AccountSettingsDrawers bind:this={userSettings} />
