<script lang="ts">
	import Modal2 from '$lib/components/common/modal/Modal2.svelte'
	import { Button } from '$lib/components/common'
	import TextInput from '$lib/components/text_input/TextInput.svelte'
	import { CalendarOff, KeyRound, Loader2 } from 'lucide-svelte'
	import { GitModelService, type GitModelConnection } from '$lib/gen'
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
	let connections: GitModelConnection[] | undefined = $state(undefined)
	let connectionsFailed = $state(false)
	let showAllConnections = $state(false)
	/** Short names given by more than one connection, shown as full paths instead. */
	const sharedNames = $derived.by(() => {
		const names = (connections ?? []).map((c) => shortName(c.path))
		return names.filter((n, i) => names.indexOf(n) !== i)
	})
	function shortName(path: string): string {
		return path.split('/').pop() ?? path
	}

	const SHOWN_CONNECTIONS = 5
	const forksGet: Record<GitModelConnection['mode'], string> = {
		none: 'not available here, so steps that use it stop without sending',
		test: 'test value: uses a test copy',
		live: 'live value: uses the real one'
	}

	const repository = $derived(gitModelState(workspace)?.repository ?? undefined)
	const branch = $derived(forkBranchName($userStore?.username ?? '', name))
	const nameIsEmpty = $derived(!/[a-z0-9]/i.test(name))

	export function open() {
		name = `Change ${itemLabel}`
		creating = false
		isOpen = true
		connections = undefined
		connectionsFailed = false
		showAllConnections = false
		GitModelService.listGitModelConnections({ workspace }).then(
			(list) => (connections = list),
			() => (connectionsFailed = true)
		)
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
				<li class="flex items-start gap-2" data-testid="edit-in-fork-connections">
					<KeyRound size={14} class="shrink-0 mt-0.5" />
					<div class="flex flex-col gap-1 min-w-0">
						<span>Connections in forks, set by your admin:</span>
						{#if connectionsFailed}
							<span data-testid="edit-in-fork-connections-failed">
								The list of connections could not be loaded.
							</span>
						{:else if connections === undefined}
							<Loader2 size={12} class="animate-spin" />
						{:else if connections.length === 0}
							<span>No connections in {workspaceName}.</span>
						{:else}
							<ul class="flex flex-col gap-0.5">
								{#each showAllConnections ? connections : connections.slice(0, SHOWN_CONNECTIONS) as c (`${c.kind}:${c.path}`)}
									<li data-testid="edit-in-fork-connection" title={c.path}>
										<span class="font-mono text-2xs text-primary"
											>{sharedNames.includes(shortName(c.path)) ? c.path : shortName(c.path)}</span
										>:
										{forksGet[c.mode]}
									</li>
								{/each}
								{#if connections.length > SHOWN_CONNECTIONS && !showAllConnections}
									<li>
										<Button
											variant="subtle"
											unifiedSize="2xs"
											onclick={() => (showAllConnections = true)}
											data-testid="edit-in-fork-connections-more"
										>
											and {connections.length - SHOWN_CONNECTIONS} more
										</Button>
									</li>
								{/if}
							</ul>
						{/if}
					</div>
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
