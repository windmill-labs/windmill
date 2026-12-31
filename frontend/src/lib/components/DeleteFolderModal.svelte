<script lang="ts">
	import ConfirmationModal from '$lib/components/common/confirmationModal/ConfirmationModal.svelte'
	import { FolderService, type GetFolderUsageResponse } from '$lib/gen'
	import { workspaceStore } from '$lib/stores'
	import { sendUserToast } from '$lib/utils'
	import { onMount } from 'svelte'

	type Props = {
		onDeleted?: (name: string) => void
	}
	let { onDeleted }: Props = $props()

	let name: string | undefined = $state()
	let usage: GetFolderUsageResponse | undefined = $state()
	let usageFailed = $state(false)
	let deleting = $state(false)

	const KINDS: [keyof GetFolderUsageResponse, string, string][] = [
		['scripts', 'script', 'scripts'],
		['flows', 'flow', 'flows'],
		['apps', 'app', 'apps'],
		['agents', 'AI agent', 'AI agents'],
		['schedules', 'schedule', 'schedules'],
		['variables', 'variable', 'variables'],
		['resources', 'resource', 'resources']
	]

	const contents = $derived(
		usage
			? KINDS.filter(([k]) => (usage?.[k] ?? 0) > 0).map(
					([k, one, many]) => `${usage![k]} ${usage![k] === 1 ? one : many}`
				)
			: []
	)

	// The folder is bound to the workspace it was opened in: browser history can switch
	// workspace without remounting, and the same name there is a different folder.
	// Leaving the workspace cancels the confirmation, so coming back does not reopen it.
	let workspace: string | undefined = $state()
	const isOpen = $derived(name !== undefined && workspace === $workspaceStore)
	onMount(() =>
		workspaceStore.subscribe((ws) => {
			if (name !== undefined && ws !== workspace) name = undefined
		})
	)

	export function open(folder: string) {
		const ws = $workspaceStore
		if (!ws) return
		name = folder
		workspace = ws
		usage = undefined
		usageFailed = false
		FolderService.getFolderUsage({ workspace: ws, name: folder })
			.then((u) => {
				if (name === folder && workspace === ws) usage = u
			})
			.catch(() => {
				if (name === folder && workspace === ws) usageFailed = true
			})
	}

	async function deleteFolder() {
		const folder = name
		const ws = workspace
		if (!folder || !ws || !isOpen) return
		deleting = true
		try {
			await FolderService.deleteFolder({ workspace: ws, name: folder })
			name = undefined
			onDeleted?.(folder)
		} catch (e) {
			sendUserToast(`Could not delete folder ${folder}: ${e?.body ?? e?.message ?? e}`, true)
		} finally {
			deleting = false
		}
	}
</script>

<ConfirmationModal
	open={isOpen}
	title="Delete folder {name}?"
	confirmationText="Delete folder"
	loading={deleting}
	alwaysPortal
	onConfirmed={deleteFolder}
	onCanceled={() => (name = undefined)}
>
	<p>This removes the folder <b>f/{name}</b> with its owners and permissions.</p>
	{#if usageFailed}
		<p class="mt-2">
			The items in this folder could not be counted. Any item under <code>f/{name}/</code> is kept, but
			users and groups who reach it only through this folder lose access.
		</p>
	{:else if !usage}
		<p class="mt-2 text-hint">Counting the items in this folder…</p>
	{:else}
		<!-- The usage counts leave out archived scripts and flows. -->
		<p class="mt-2">
			{#if contents.length}
				The folder holds {contents.join(', ')}. These items, and any archived scripts and flows, are
				not deleted.
			{:else}
				The folder holds no active items. Any archived scripts and flows in it are not deleted.
			{/if}
			They keep their path under <code>f/{name}/</code>, but users and groups who reach them only
			through this folder lose access. Admins, and users granted access on an item itself, keep
			theirs.
		</p>
		<p class="mt-2">
			A folder created later with the same name gives these items its own permissions.
		</p>
	{/if}
</ConfirmationModal>
