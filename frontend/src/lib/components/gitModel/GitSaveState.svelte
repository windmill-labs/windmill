<script lang="ts">
	import { base } from '$app/paths'
	import { Button } from '$lib/components/common'
	import Tooltip from '$lib/components/meltComponents/Tooltip.svelte'
	import { sendUserToast } from '$lib/toast'
	import { CircleAlert, GitCommitHorizontal, Loader2, RotateCw } from 'lucide-svelte'
	import { branchSaveState, gitModelPushes, retryGitModelPushes } from './gitModel.svelte'

	interface Props {
		/** The fork whose branch this tells about. */
		workspace: string
	}

	let { workspace }: Props = $props()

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

<div class="flex items-center gap-2 shrink-0" data-testid="git-save-state">
	{#if save.kind === 'saved'}
		<span class="text-secondary">Saved to Git</span>
		<span
			class="inline-flex items-center gap-1 font-mono text-2xs text-secondary"
			title="Last commit on this fork's branch"
			data-testid="git-save-sha"
		>
			<GitCommitHorizontal size={12} class="shrink-0" />
			{save.sha.slice(0, 7)}
		</span>
	{:else if save.kind === 'saving'}
		<span class="inline-flex items-center gap-1 text-secondary">
			<Loader2 size={12} class="animate-spin" />
			Saving to Git
		</span>
	{:else if save.kind === 'failed'}
		<Tooltip class="inline-flex items-center">
			<span
				class="inline-flex items-center gap-1 text-red-500 font-medium"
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
	{/if}
</div>
