<script lang="ts">
	import { GitSyncService, WorkspaceService, type BranchPullRequest } from '$lib/gen'
	import { deleteWorkspaceAndWait, isDeletionPending } from '$lib/utils/deleteWorkspace'
	import { logForkGit, pickPullRequest } from '$lib/forkPullRequests'
	import { sendUserToast } from '$lib/toast'
	import { clearStores, switchWorkspace } from '$lib/storeUtils'
	import { goto } from '$lib/navigation'
	import { userWorkspaces, workspaceStore } from '$lib/stores'
	import { findWorkspaceDescendants, workspaceIsFork } from '$lib/utils/workspaceHierarchy'
	import {
		deleteSessionsForWorkspace,
		reconcileAfterWorkspaceChange
	} from '$lib/components/sessions/sessionState.svelte'
	import ConfirmationModal from '../common/confirmationModal/ConfirmationModal.svelte'
	import Toggle from '$lib/components/Toggle.svelte'

	type ForkedDatatable = {
		name: string
		resourceType: string
		resourcePath: string
		dropOnDelete: boolean
	}

	/** One repository the server would delete the fork's branch in. `checked` is false when its
	 *  pull requests could not be listed: the server still deletes there, so it is shown, unknown. */
	type ForkBranch = {
		repo: string
		branch: string
		prState: BranchPullRequest['state'] | undefined
		checked: boolean
	}

	let open = $state(false)
	let forkedDatatables: ForkedDatatable[] = $state([])
	let deleteForkedChildren = $state(false)
	let forkBranches: ForkBranch[] = $state([])
	let branchesLoading = $state(false)
	let branchesSeq = 0
	let deleteBranches = $state(false)
	// Deleting the head branch closes its PR, so a PR still under review, or one that could not be
	// checked, is called out.
	const openPrBranches = $derived(
		forkBranches.filter((b) => b.prState === 'open' || b.prState === 'draft')
	)
	const uncheckedBranches = $derived(forkBranches.filter((b) => !b.checked))

	const forkedDescendants = $derived(
		$workspaceStore ? findWorkspaceDescendants($workspaceStore, $userWorkspaces ?? []) : []
	)
	// Fork/dev workspaces are detected by their parent link, not the `wm-fork-` id prefix — except
	// that the prefix answers before the workspace list has loaded, which is why the entry must be
	// present and non-dev rather than merely absent from it. A dev workspace is torn down by
	// detaching it, never deleted from here, and this guard also holds an already-open modal.
	const currentWsIsFork = $derived.by(() => {
		const current = $userWorkspaces?.find((w) => w.id === $workspaceStore)
		return (
			!!current &&
			workspaceIsFork($workspaceStore, $userWorkspaces ?? []) &&
			!current.is_dev_workspace
		)
	})

	async function loadForkedDatatables() {
		if (!$workspaceStore) return
		try {
			const settings = await WorkspaceService.getPublicSettings({ workspace: $workspaceStore })
			const datatables = settings.datatable?.datatables ?? {}
			forkedDatatables = Object.entries(datatables)
				// A clone owns its database and is droppable; an entry pointing at the parent's is
				// not this workspace's to drop, and never carries a clone stamp anyway.
				.filter(([_, dt]) => dt.forked_from != null && dt.database != null)
				.map(([name, dt]) => ({
					name,
					resourceType: dt.database?.resource_type ?? 'instance',
					resourcePath: dt.database?.resource_path ?? '',
					dropOnDelete: true
				}))
		} catch {
			forkedDatatables = []
		}
	}

	// Asks the git host, so it fills the branch section in after the modal is open rather than
	// holding the modal on a slow host. The toggle stays off until the answer is in.
	async function loadForkBranches(workspace: string) {
		const seq = ++branchesSeq
		forkBranches = []
		deleteBranches = false
		branchesLoading = true
		let loaded: ForkBranch[] = []
		try {
			// Fresh: a cached "merged" could hide a request opened since, which deleting would close.
			const repos = await GitSyncService.listForkPullRequests({ workspace, fresh: true })
			loaded = repos.map((r) => ({
				repo: r.git_repo_resource_path,
				branch: r.branch,
				prState: pickPullRequest(r.pull_requests)?.state,
				checked: !r.error
			}))
		} catch {
			loaded = []
		}
		// Offered by default only once the work has landed everywhere it would be deleted: merged
		// through the pull request, or deployed to the parent from Windmill, which closes it.
		const landed =
			loaded.length > 0 &&
			loaded.every((b) => b.checked) &&
			(loaded.every((b) => b.prState === 'merged') || (await forkFullyDeployed(workspace)))
		if (seq !== branchesSeq) return
		forkBranches = loaded
		branchesLoading = false
		deleteBranches = landed
	}

	/** Nothing left to deploy to the parent, as the caller sees it. */
	async function forkFullyDeployed(workspace: string): Promise<boolean> {
		const parent = $userWorkspaces?.find((w) => w.id === workspace)?.parent_workspace_id
		if (!parent) return false
		try {
			const cmp = await WorkspaceService.compareWorkspaces({
				workspace: parent,
				targetWorkspaceId: workspace
			})
			return (
				!cmp.skipped_comparison &&
				cmp.hidden_ahead.total === 0 &&
				cmp.diffs.every((d) => d.ahead === 0)
			)
		} catch {
			return false
		}
	}

	// The caller only surfaces the affordance for forked workspaces; the modal also self-guards its
	// markup on `currentWsIsFork` below.
	export async function openModal() {
		await loadForkedDatatables()
		deleteForkedChildren = false
		if ($workspaceStore) loadForkBranches($workspaceStore)
		open = true
	}

	/** False when a branch could not be deleted: the fork is kept so the delete can be retried. */
	async function deleteBranchesFirst(
		workspace: string,
		telemetryWorkspace: string | undefined
	): Promise<boolean> {
		try {
			const results = await GitSyncService.deleteForkBranch({ workspace })
			const failed = results.filter((r) => r.error)
			for (const r of results.filter((r) => r.deleted)) {
				if (!telemetryWorkspace) continue
				logForkGit(
					telemetryWorkspace,
					'branch_delete',
					forkBranches.find((b) => b.repo === r.git_repo_resource_path)?.prState ?? 'none'
				)
			}
			if (failed.length > 0) {
				sendUserToast(
					`The fork was not deleted: ${failed.map((r) => `${r.git_repo_resource_path}: ${r.error}`).join('; ')}`,
					true
				)
				return false
			}
			return true
		} catch (err) {
			sendUserToast(`The fork was not deleted: could not delete its git branch: ${err}`, true)
			return false
		}
	}

	async function deleteFork() {
		const workspace = $workspaceStore ?? ''
		// Capture the parent before delete so we can land the user there
		// instead of dropping them back on the workspace-picker menu.
		// Only valid if the parent is still in the user's workspace list.
		const parentId = $userWorkspaces.find((w) => w.id === workspace)?.parent_workspace_id
		const parentStillAccessible = !!(parentId && $userWorkspaces.find((w) => w.id === parentId))
		const dbsToDrop = forkedDatatables.filter((dt) => dt.dropOnDelete).map((dt) => dt.name)

		// First: once the fork is gone, nothing can reach the credential that deletes its branch.
		// The usage event is sent through the parent: the batch flushes after the fork is deleted.
		if (
			deleteBranches &&
			forkBranches.length > 0 &&
			!(await deleteBranchesFirst(workspace, (parentStillAccessible && parentId) || undefined))
		) {
			return
		}

		if (dbsToDrop.length > 0) {
			const errors = await WorkspaceService.dropForkedDatatableDatabases({
				workspace,
				requestBody: { datatable_names: dbsToDrop }
			})
			for (const err of errors) {
				sendUserToast(err, true)
			}
		}

		// Fork-scoped ducklake namespaces (metadata schemas + data files) — driven by the
		// backend registry, so no per-lake selection is needed. Best-effort: a failure is
		// surfaced but doesn't block the workspace delete (the registry rows survive a
		// failed cleanup and re-creating the same fork id retries it — the toast tells the
		// user something was left behind).
		try {
			const dlErrors = await WorkspaceService.dropForkedDucklakeNamespaces({ workspace })
			for (const err of dlErrors) {
				sendUserToast(err, true)
			}
		} catch (err) {
			sendUserToast(`Failed to drop fork ducklake namespaces: ${err}`, true)
		}

		if (deleteForkedChildren && forkedDescendants.length > 0) {
			for (const child of forkedDescendants) {
				try {
					await WorkspaceService.dropForkedDucklakeNamespaces({ workspace: child.id }).then(
						(errs) => errs.forEach((e) => sendUserToast(e, true)),
						(err) =>
							sendUserToast(`Failed to drop fork ducklake namespaces of ${child.id}: ${err}`, true)
					)
					await deleteWorkspaceAndWait(child.id)
				} catch (err) {
					sendUserToast(`Failed to delete forked child ${child.id}: ${err}`, true)
					return
				}
				// Backend delete is authoritative; session cleanup is best-effort so a
				// local failure can't abort the remaining (parent) deletes.
				await deleteSessionsForWorkspace(child.id).catch((e) =>
					console.error(`Session cleanup for ${child.id} failed`, e)
				)
			}
		}

		const result = await WorkspaceService.deleteWorkspace({ workspace })
		// The server names any data table in another workspace that this delete left governed by
		// nothing. Only surfaced when there is something to say.
		if (typeof result === 'string' && result.includes('no longer resolve')) {
			sendUserToast(result, 'warning', [], undefined, 20000)
		}
		await deleteSessionsForWorkspace(workspace).catch((e) =>
			console.error('Session cleanup after workspace delete failed', e)
		)
		sendUserToast(isDeletionPending(result) ? result : 'You deleted the workspace')
		if (parentStillAccessible && parentId) {
			// Refresh the workspace list AND reconcile session lifecycle before
			// landing on the parent. The refresh keeps the sidebar's
			// `visibleSessions` filter from rendering every committed session as
			// "Fork — no longer available" (it reads `$userWorkspaces`, which
			// `clearStores()` would null). The reconcile re-roots surviving child
			// forks: deleting this fork without "delete children" re-parents them
			// via the backend's ON DELETE SET NULL, so their sessions' stored
			// `workspace_root_id` must be recomputed off the now-deleted ancestor.
			// A reconcile failure must NOT strand the user on the just-deleted
			// workspace — always fall through to the parent switch + navigation.
			try {
				await reconcileAfterWorkspaceChange()
			} catch (e) {
				console.error('Failed to reconcile sessions after workspace delete', e)
			}
			switchWorkspace(parentId)
			await goto('/')
		} else {
			clearStores()
			await goto('/user/workspaces')
		}
	}
</script>

{#if currentWsIsFork}
	<!-- `alwaysPortal`: this sits in the sidebar, whose mobile slide-in panel keeps a `transform`
	     that would otherwise confine the dialog to the panel's width. -->
	<ConfirmationModal
		{open}
		alwaysPortal
		title="Delete forked workspace"
		confirmationText="Remove"
		on:canceled={() => {
			open = false
		}}
		on:confirmed={() => {
			open = false
			deleteFork()
		}}
	>
		<div class="flex flex-col w-full space-y-4">
			<span>Are you sure you want to delete this workspace fork? (deleting {$workspaceStore})</span>
			{#if forkedDescendants.length > 0}
				<div class="border rounded-md divide-y">
					<div class="px-4 py-2 flex items-center justify-between gap-2">
						<div class="flex flex-col min-w-0">
							<span class="text-xs font-semibold text-secondary">Forked children</span>
							<span class="text-3xs text-hint">
								This fork has {forkedDescendants.length} forked
								{forkedDescendants.length === 1 ? 'child' : 'children'} (transitively).
							</span>
						</div>
						<Toggle
							class="shrink-0"
							size="xs"
							bind:checked={deleteForkedChildren}
							options={{ right: 'Also delete children' }}
						/>
					</div>
					<ul class="px-4 py-2 text-3xs text-hint max-h-32 overflow-y-auto">
						{#each forkedDescendants as child}
							<li class="font-mono truncate" title={child.id}>{child.id}</li>
						{/each}
					</ul>
				</div>
			{/if}
			{#if branchesLoading}
				<span class="text-3xs text-hint">Checking the fork's git branch…</span>
			{:else if forkBranches.length > 0}
				<div class="border rounded-md divide-y">
					<div class="px-4 py-2 flex items-center justify-between gap-2">
						<div class="flex flex-col min-w-0">
							<span class="text-xs font-semibold text-secondary">Git branch</span>
							{#each forkBranches as b}
								<span class="text-3xs text-hint font-mono truncate" title={b.branch || b.repo}
									>{b.branch || b.repo}</span
								>
								<span class="text-3xs text-hint">
									{!b.checked
										? 'Could not check it on the git host'
										: b.prState
											? `Pull request ${b.prState}`
											: 'No pull request'}
								</span>
							{/each}
						</div>
						<Toggle
							class="shrink-0"
							size="xs"
							bind:checked={deleteBranches}
							options={{ right: 'Also delete branch' }}
						/>
					</div>
					{#if deleteBranches && openPrBranches.length > 0}
						<div class="px-4 py-2 text-3xs text-orange-600 dark:text-orange-400">
							Its pull request is still {openPrBranches[0].prState}: deleting the branch closes it.
						</div>
					{:else if deleteBranches && uncheckedBranches.length > 0}
						<div class="px-4 py-2 text-3xs text-orange-600 dark:text-orange-400">
							A pull request from this branch could not be checked: deleting the branch closes any
							still open.
						</div>
					{/if}
				</div>
			{/if}
			{#if forkedDatatables.length > 0}
				<div class="border rounded-md divide-y">
					<div class="px-4 py-2 text-xs font-semibold text-secondary"> Forked databases </div>
					{#each forkedDatatables as dt}
						<div class="flex items-center justify-between px-4 py-2">
							<div class="flex flex-col">
								<span class="text-xs font-medium text-secondary">{dt.name}</span>
								<span class="text-3xs text-hint">
									{dt.resourceType === 'instance'
										? dt.resourcePath
										: `${$workspaceStore?.replace(/-/g, '_')}__${dt.name}`}
								</span>
							</div>
							<Toggle
								class="shrink-0"
								size="xs"
								bind:checked={dt.dropOnDelete}
								options={{ right: 'Drop database' }}
							/>
						</div>
					{/each}
				</div>
			{/if}
		</div>
	</ConfirmationModal>
{/if}
