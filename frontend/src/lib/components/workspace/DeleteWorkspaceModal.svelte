<script lang="ts">
	import { isCloudHosted } from '$lib/cloud'
	import ConfirmationModal from '$lib/components/common/confirmationModal/ConfirmationModal.svelte'
	import TextInput from '$lib/components/text_input/TextInput.svelte'
	import {
		countSessionsForWorkspace,
		deleteSessionsForWorkspace,
		reconcileAfterWorkspaceChange
	} from '$lib/components/sessions/sessionState.svelte'
	import { WorkspaceService } from '$lib/gen'
	import { sendUserToast } from '$lib/toast'

	interface Props {
		onDeleted: (workspaceId: string) => void | Promise<void>
	}

	let { onDeleted }: Props = $props()

	let target: { id: string; typeId: boolean } | undefined = $state()
	let sessionCount = $state(0)
	let typedId = $state('')
	const confirmDisabled = $derived(!!target?.typeId && typedId.trim() !== target.id)

	/** `typeId`: ask for the workspace ID typed out before deleting. */
	export async function open(workspaceId: string, typeId: boolean) {
		sessionCount = await countSessionsForWorkspace(workspaceId)
		typedId = ''
		target = { id: workspaceId, typeId }
	}

	async function deleteTarget() {
		if (!target) return
		const ws = target.id
		target = undefined
		await WorkspaceService.deleteWorkspace({ workspace: ws })
		sendUserToast(`Deleted workspace ${ws}`)
		// Best-effort client cleanup: a local IndexedDB failure must not keep the caller on the
		// deleted workspace.
		try {
			await deleteSessionsForWorkspace(ws)
			await reconcileAfterWorkspaceChange()
		} catch (e) {
			console.error('Session cleanup after workspace delete failed', e)
		}
		await onDeleted(ws)
	}
</script>

<ConfirmationModal
	open={target !== undefined}
	title="Delete workspace"
	confirmationText="Delete"
	{confirmDisabled}
	onConfirmed={deleteTarget}
	onCanceled={() => (target = undefined)}
>
	<div class="flex flex-col gap-2">
		<span>
			Permanently deleting this workspace also permanently deletes its AI sessions{sessionCount > 0
				? ` (${sessionCount})`
				: ''}. This cannot be undone.
		</span>
		{#if isCloudHosted()}
			<span>
				We take regular backups, so a copy of the data remains in them until it is permanently
				purged in 14 days.
			</span>
		{/if}
		{#if target?.typeId}
			<div class="flex flex-col gap-1 mt-2">
				<span class="text-xs text-primary">
					Type <span class="font-mono font-semibold">{target.id}</span> to confirm.
				</span>
				<TextInput
					bind:value={typedId}
					inputProps={{
						type: 'text',
						autocomplete: 'off',
						spellcheck: false,
						'aria-label': 'Workspace ID'
					}}
				/>
			</div>
		{/if}
	</div>
</ConfirmationModal>
