<script lang="ts">
	import Modal2 from '$lib/components/common/modal/Modal2.svelte'
	import { Button } from '$lib/components/common'
	import TextInput from '$lib/components/text_input/TextInput.svelte'
	import { CalendarOff, KeyRound, Loader2 } from 'lucide-svelte'
	import { GitModelService } from '$lib/gen'
	import { userStore } from '$lib/stores'
	import { goto } from '$lib/navigation'
	import { sendUserToast } from '$lib/toast'
	import { refreshWorkspaceList } from '$lib/workspaceCreation'
	import GitBranchLabel from './GitBranchLabel.svelte'
	import { forkBranchName, gitModelState } from './gitModel.svelte'

	interface Props {
		/** The live workspace the item is in. */
		workspace: string
		workspaceName: string
		itemKind: 'flow' | 'script'
		itemPath: string
		/** Prefills the fork's name. */
		itemLabel: string
	}

	let { workspace, workspaceName, itemKind, itemPath, itemLabel }: Props = $props()

	let isOpen = $state(false)
	let name = $state('')
	let creating = $state(false)

	const repository = $derived(gitModelState(workspace)?.repository ?? undefined)
	const branch = $derived(forkBranchName($userStore?.username ?? '', name))
	const nameIsEmpty = $derived(!/[a-z0-9]/i.test(name))

	export function open() {
		name = `Change ${itemLabel}`
		creating = false
		isOpen = true
	}

	async function create() {
		creating = true
		try {
			const fork = await GitModelService.editInGitModelFork({
				workspace,
				requestBody: { title: name.trim(), item_kind: itemKind, item_path: itemPath }
			})
			// The detail page carries `?workspace=` of live, which would switch straight back: the
			// fork is entered through the editor URL's own `?workspace=` instead.
			await refreshWorkspaceList()
			isOpen = false
			await goto(
				`/${itemKind === 'flow' ? 'flows' : 'scripts'}/edit/${itemPath}?workspace=${encodeURIComponent(fork.fork_workspace_id)}`
			)
		} catch (e) {
			sendUserToast(`Could not create the fork: ${e?.body ?? e?.message ?? e}`, true)
		} finally {
			creating = false
		}
	}
</script>

<Modal2
	title="Edit in a fork"
	fixedWidth="sm"
	fixedHeight="adaptive"
	formStyling
	preventDismiss={creating}
	closeOnOutsideClick={false}
	bind:isOpen
>
	<div class="flex flex-col gap-4 w-full text-xs" data-testid="edit-in-fork-dialog">
		<p class="text-secondary">
			Your changes go in a fork: a copy of {workspaceName} where you can edit, run and test. Live is
			not changed until a reviewer merges your review.
		</p>

		<label class="flex flex-col gap-1">
			<span class="text-xs font-semibold text-emphasis">What are you changing?</span>
			<TextInput
				bind:value={name}
				inputProps={{
					placeholder: 'A few words',
					disabled: creating,
					'data-testid': 'edit-in-fork-name',
					onkeydown: (e: KeyboardEvent) => {
						if (e.key === 'Enter' && !nameIsEmpty && !creating) create()
					}
				}}
			/>
		</label>

		<div class="rounded-md border bg-surface-tertiary p-3 flex flex-col gap-2">
			<div class="text-xs font-semibold text-emphasis">What this fork can reach</div>
			<ul class="flex flex-col gap-1.5 text-secondary">
				<li class="flex items-start gap-2">
					<CalendarOff size={14} class="shrink-0 mt-0.5" />
					<span>Live flows, schedules and triggers keep running in {workspaceName}.</span>
				</li>
				<li class="flex items-start gap-2">
					<KeyRound size={14} class="shrink-0 mt-0.5" />
					<span>Connections in forks are set by your admin.</span>
				</li>
			</ul>
		</div>

		{#if !nameIsEmpty}
			<div
				class="flex flex-wrap items-center gap-1 text-2xs text-secondary"
				data-testid="edit-in-fork-branch"
			>
				Branch <GitBranchLabel {branch} />
				{#if repository}
					on
					<span class="font-mono text-2xs whitespace-nowrap"
						>{repository.owner}/{repository.repo}</span
					>
				{/if}
			</div>
		{/if}

		<div class="flex justify-end items-center gap-2 pt-1">
			{#if creating}
				<span class="flex items-center gap-1.5 text-secondary mr-auto">
					<Loader2 size={14} class="animate-spin shrink-0" />
					Creating the branch and copying {workspaceName}…
				</span>
			{/if}
			<Button
				variant="default"
				unifiedSize="md"
				disabled={creating}
				onclick={() => (isOpen = false)}
				data-testid="edit-in-fork-cancel"
			>
				Cancel
			</Button>
			<Button
				variant="accent"
				unifiedSize="md"
				disabled={nameIsEmpty || creating}
				onclick={create}
				data-testid="edit-in-fork-create"
			>
				Create fork and edit
			</Button>
		</div>
	</div>
</Modal2>
