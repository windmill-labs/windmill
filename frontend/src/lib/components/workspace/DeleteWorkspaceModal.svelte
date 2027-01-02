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

	interface Target {
		id: string
		/** Ask for the workspace ID typed out before deleting. */
		typeId: boolean
		isFork: boolean
	}

	let target: Target | undefined = $state()
	let sessionCount = $state(0)
	let typedId = $state('')
	const confirmDisabled = $derived(!!target?.typeId && typedId.trim() !== target.id)

	export async function open(workspace: Target) {
		sessionCount = await countSessionsForWorkspace(workspace.id)
		typedId = ''
		target = workspace
	}

	async function deleteTarget() {
		if (!target) return
		const ws = target.id
		target = undefined
		const result = await WorkspaceService.deleteWorkspace({ workspace: ws })
		// The server names any data table in another workspace that this left governed by nothing.
		if (result.includes('no longer resolve')) {
			sendUserToast(result, 'warning', [], undefined, 20000)
		}
		// A large workspace is still being deleted when the server answers.
		const pending = result.includes('continues in the background')
		sendUserToast(pending ? result : `Deleted workspace ${ws}`)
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
		{#if target?.isFork}
			<span>Databases cloned for this fork's data tables are not dropped.</span>
		{/if}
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
