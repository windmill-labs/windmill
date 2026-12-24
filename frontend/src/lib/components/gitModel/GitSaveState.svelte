<script lang="ts">
	import { base } from '$app/paths'
	import { Button } from '$lib/components/common'
	import Tooltip from '$lib/components/meltComponents/Tooltip.svelte'
	import { sendUserToast } from '$lib/toast'
	import { CircleAlert, GitBranch, Loader2, RotateCw } from 'lucide-svelte'
	import { branchSaveState, gitModelPushes, retryGitModelPushes } from './gitModel.svelte'

	interface Props {
		/** The fork whose branch this tells about. */
		workspace: string
		branch: string
	}

	let { workspace, branch }: Props = $props()

	const save = $derived(branchSaveState(gitModelPushes(workspace)))
	let retrying = $state(false)

	async function retry() {
		if (save.kind !== 'failed') return
		retrying = true
		try {
			await retryGitModelPushes(workspace, save.failed)
		} catch (e) {
			sendUserToast(`Could not save to Git again: ${(e as Error)?.message ?? e}`, true)
		} finally {
			retrying = false
		}
	}
</script>

<!-- The branch and commit are for developers: quiet, at the end of the bar, out of the sentence
     someone who is not one reads first. Only a failure speaks up. -->
<div class="flex items-center gap-2 shrink-0 min-w-0" data-testid="git-save-state">
	{#if save.kind === 'failed'}
		<Tooltip class="inline-flex items-center">
			<span
				class="inline-flex items-center gap-1 text-red-600 dark:text-red-400 font-medium"
				data-testid="git-save-failed"
			>
				<CircleAlert size={12} class="shrink-0" />
				Not saved to Git
			</span>
			{#snippet text()}
				{save.kind === 'failed' ? save.error : ''} Your deploy is kept in this fork; Windmill tries again
				on its own.
			{/snippet}
		</Tooltip>
		<Button
			variant="default"
			unifiedSize="xs"
			startIcon={{ icon: RotateCw }}
			loading={retrying}
			onClick={retry}
		>
			Retry
		</Button>
		<a href="{base}/git_activity?failed_only=true" class="text-2xs" data-testid="git-save-activity"
			>Details</a
		>
	{:else}
		<Tooltip class="inline-flex items-center min-w-0" placement="bottom-end">
			<span
				class="inline-flex items-center gap-1 font-mono text-2xs text-secondary min-w-0 max-w-72"
				data-testid="git-branch-label"
			>
				{#if save.kind === 'saving'}
					<Loader2 size={12} class="animate-spin shrink-0" />
				{:else}
					<GitBranch size={12} class="shrink-0" />
				{/if}
				<span class="truncate">{branch}</span>
				{#if save.kind === 'saved'}
					<span class="shrink-0" data-testid="git-save-sha">@ {save.sha.slice(0, 7)}</span>
				{/if}
			</span>
			{#snippet text()}
				{#if save.kind === 'saving'}
					Saving your last deploy to Git, on branch {branch}.
				{:else if save.kind === 'saved'}
					Every deploy here is saved to Git: last commit {save.sha.slice(0, 7)} on branch {branch}.
				{:else}
					This fork's branch. A deploy here becomes a commit on it.
				{/if}
			{/snippet}
		</Tooltip>
	{/if}
</div>
