<!--
@component
Deletes the signed-in account, and the workspaces it is an admin of that the user picks. Cloud
only: the server refuses it elsewhere.
-->
<script lang="ts">
	import { base } from '$app/paths'
	import { Alert, Badge, Button } from '$lib/components/common'
	import Checkbox from '$lib/components/common/checkbox/Checkbox.svelte'
	import ConfirmationModal from '$lib/components/common/confirmationModal/ConfirmationModal.svelte'
	import { deleteSessionsForWorkspace } from '$lib/components/sessions/sessionState.svelte'
	import TextInput from '$lib/components/text_input/TextInput.svelte'
	import {
		ApiError,
		UserService,
		WorkspaceService,
		type GetAccountDeletionPreviewResponse
	} from '$lib/gen'
	import { clearUser } from '$lib/logout'
	import { goto } from '$lib/navigation'
	import { usersWorkspaceStore, workspaceStore } from '$lib/stores'
	import { sendUserToast } from '$lib/toast'
	import { pluralize } from '$lib/utils'

	type AdminWorkspace = GetAccountDeletionPreviewResponse[number]

	let open = $state(false)
	let loadingPreview = $state(false)
	let workspaces: AdminWorkspace[] = $state([])
	let selected: string[] = $state([])
	let typedEmail = $state('')
	let progress: string | undefined = $state()
	let error: string | undefined = $state()

	const email = $derived($usersWorkspaceStore?.email ?? '')
	const deletable = $derived(workspaces.filter((w) => !w.paid_plan))
	// Deleting the account would leave these billed with nobody able to reach their settings.
	const blocking = $derived(workspaces.filter((w) => w.paid_plan && w.other_admins === 0))
	const leftWithoutAdmin = $derived(
		deletable.filter((w) => w.other_admins === 0 && !selected.includes(w.id))
	)
	const confirmDisabled = $derived(
		blocking.length > 0 || !email || typedEmail.trim().toLowerCase() !== email.toLowerCase()
	)

	async function openModal() {
		loadingPreview = true
		try {
			workspaces = await UserService.getAccountDeletionPreview()
			// A workspace other people work in is theirs too: deleting it has to be picked.
			selected = workspaces.filter((w) => !w.paid_plan && w.other_members === 0).map((w) => w.id)
			typedEmail = ''
			error = undefined
			open = true
		} finally {
			loadingPreview = false
		}
	}

	function toggle(id: string) {
		selected = selected.includes(id) ? selected.filter((s) => s !== id) : [...selected, id]
	}

	/** A dev workspace has to go before its production workspace, so the deepest go first. */
	function inDeletionOrder(ids: string[]): string[] {
		const parents = new Map(workspaces.map((w) => [w.id, w.parent_workspace_id]))
		const depth = (id: string) => {
			let d = 0
			for (let p = parents.get(id); p && d <= parents.size; p = parents.get(p)) d++
			return d
		}
		return [...ids].sort((a, b) => depth(b) - depth(a))
	}

	/** Resolves once the workspace is gone, however many proxy timeouts that outlasts. */
	async function deleteWorkspace(id: string) {
		while (true) {
			try {
				const result = await WorkspaceService.deleteWorkspace({ workspace: id })
				// The server names any data table in another workspace that this left governed by nothing.
				if (result.includes('no longer resolve')) {
					sendUserToast(result, 'warning', [], undefined, 20000)
				}
				return
			} catch (e) {
				if (!(await UserService.getAccountDeletionPreview()).some((w) => w.id === id)) return
				// A proxy gave up waiting while the server goes on deleting. Asking again waits for
				// that deletion to end.
				if (!(e instanceof ApiError && (e.status === 504 || e.status === 524))) throw e
			}
		}
	}

	async function deleteAccount() {
		error = undefined
		const ids = inDeletionOrder(selected)
		const openWorkspace = $workspaceStore
		try {
			for (const [i, id] of ids.entries()) {
				progress = `Deleting workspace ${id} (${i + 1} of ${ids.length})`
				await deleteWorkspace(id)
				workspaces = workspaces.filter((w) => w.id !== id)
				selected = selected.filter((s) => s !== id)
				// Best effort: a local IndexedDB failure must not stop the deletion.
				await deleteSessionsForWorkspace(id).catch((e) =>
					console.error('Session cleanup after workspace delete failed', e)
				)
			}
			progress = 'Deleting your account'
			await UserService.deleteAccount()
		} catch (e) {
			const message = e instanceof ApiError ? String(e.body ?? e.message) : String(e)
			error = `Your account was not deleted. ${message}`
			const deleted = ids.filter((id) => !selected.includes(id))
			if (deleted.length > 0) {
				// Replaced rather than cleared: the email confirming a retry is read from it.
				await WorkspaceService.listUserWorkspaces().then(
					(list) => usersWorkspaceStore.set(list),
					(e) => console.error('Could not refresh the workspace list', e)
				)
			}
			if (openWorkspace && deleted.includes(openWorkspace)) {
				workspaceStore.set(undefined)
				if (window.location.pathname !== `${base}/user/workspaces`) {
					// The page underneath is of a workspace that is gone.
					open = false
					sendUserToast(error, true)
					await goto('/user/workspaces')
				}
			}
			return
		} finally {
			progress = undefined
		}
		open = false
		await clearUser()
		sendUserToast('Your account was deleted')
		await goto('/user/login', { replaceState: true })
	}
</script>

<div class="flex flex-col gap-1">
	<div class="text-xs text-emphasis font-semibold">Delete account</div>
	<span class="text-xs text-secondary">
		Permanently deletes your account and removes you from every workspace. You can also delete the
		workspaces you are an admin of.
	</span>
	<div class="mt-1 flex">
		<Button
			variant="default"
			unifiedSize="sm"
			destructive
			loading={loadingPreview}
			disabled={open}
			onClick={() => void openModal()}
		>
			Delete account
		</Button>
	</div>
</div>

<ConfirmationModal
	{open}
	alwaysPortal
	confirmOnEnter={false}
	title="Delete account"
	confirmationText={selected.length > 0
		? `Delete account and ${pluralize(selected.length, 'workspace')}`
		: 'Delete account'}
	loading={progress !== undefined}
	{confirmDisabled}
	onConfirmed={deleteAccount}
	onCanceled={() => (open = false)}
>
	<div class="flex flex-col gap-3 text-xs">
		<span>
			This deletes your account, its tokens and its drafts, and removes you from every workspace. It
			cannot be undone. In the workspaces you do not delete, the scripts, flows and apps you
			deployed stay.
		</span>

		{#if blocking.length > 0}
			<Alert type="error" size="xs" title="You are the only admin of workspaces on a paid plan">
				Before deleting your account, name another admin in
				<b>{blocking.map((w) => w.id).join(', ')}</b>, or cancel the subscription from the workspace's
				billing settings. For an enterprise plan or an archived workspace, contact
				support@windmill.dev.
			</Alert>
		{/if}

		{#if workspaces.length > 0}
			<div class="flex flex-col gap-1">
				<div class="flex items-center justify-between gap-2">
					<span class="text-emphasis font-semibold">Workspaces to delete</span>
					{#if deletable.length > 1}
						{@const all = selected.length === deletable.length}
						<Button
							variant="subtle"
							unifiedSize="xs"
							disabled={progress !== undefined}
							onClick={() => (selected = all ? [] : deletable.map((w) => w.id))}
						>
							{all ? 'Clear selection' : 'Select all'}
						</Button>
					{/if}
				</div>
				<div class="flex flex-col border rounded-md divide-y max-h-60 overflow-y-auto">
					{#each workspaces as w (w.id)}
						<label class="flex items-center gap-2 px-2 py-1.5">
							<Checkbox
								class="shrink-0"
								checked={selected.includes(w.id)}
								disabled={!!w.paid_plan || progress !== undefined}
								onChange={() => toggle(w.id)}
							/>
							<span class="min-w-0 flex-1 truncate">
								<span class="font-semibold text-emphasis">{w.name}</span>
								<span class="font-mono text-2xs text-secondary">{w.id}</span>
							</span>
							{#if w.archived}
								<Badge color="gray">Archived</Badge>
							{/if}
							{#if w.paid_plan}
								<Badge color="gray">
									{w.paid_plan === 'enterprise' ? 'Enterprise plan' : 'Active subscription'}
								</Badge>
							{/if}
							{#if w.other_members > 0}
								<Badge color="yellow">{pluralize(w.other_members, 'other member')}</Badge>
							{/if}
						</label>
					{/each}
				</div>
				<span class="text-secondary">
					Deleting a workspace deletes everything in it, for all its members. We take regular
					backups, so a copy of the data remains in them until it is permanently purged in 14 days.
				</span>
				{#if leftWithoutAdmin.length > 0}
					<span class="text-secondary">
						Left without an admin: <b>{leftWithoutAdmin.map((w) => w.id).join(', ')}</b>.
					</span>
				{/if}
			</div>
		{/if}

		<div class="flex flex-col gap-1">
			<span class="text-primary">
				Type <span class="font-mono font-semibold">{email}</span> to confirm.
			</span>
			<TextInput
				bind:value={typedEmail}
				inputProps={{
					type: 'text',
					autocomplete: 'off',
					spellcheck: false,
					disabled: progress !== undefined,
					'aria-label': 'Your email'
				}}
			/>
		</div>

		{#if progress}
			<span class="text-primary">{progress}. Keep this page open.</span>
		{/if}
		{#if error}
			<Alert type="error" size="xs" title="Deletion stopped">{error}</Alert>
		{/if}
	</div>
</ConfirmationModal>
