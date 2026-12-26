<script lang="ts">
	import { Badge, Button } from '$lib/components/common'
	import { GitFork } from 'lucide-svelte'
	import { userWorkspaces, workspaceStore } from '$lib/stores'
	import GitBranchLabel from './GitBranchLabel.svelte'
	import GitSaveState from './GitSaveState.svelte'
	import { gitModelState } from './gitModel.svelte'
	import { gitModelReview } from './gitModelReview.svelte'
	import AskForReviewDialog from './AskForReviewDialog.svelte'

	interface Props {
		/** Width in rem of the navigation rail the page column runs under. */
		leftInset?: number
	}

	let { leftInset = 0 }: Props = $props()

	const fork = $derived(gitModelState($workspaceStore ?? undefined)?.fork ?? undefined)
	const review = $derived(fork ? gitModelReview($workspaceStore ?? undefined) : undefined)
	const reviewLabel = $derived(
		!review
			? ''
			: review.state === 'merged'
				? 'Merged'
				: review.state === 'closed'
					? 'Review closed'
					: review.verdict.state === 'success'
						? 'Approved'
						: review.verdict.state === 'failure'
							? 'Changes requested'
							: 'In review'
	)
	let askDialog: AskForReviewDialog | undefined = $state()
	const liveName = $derived(
		fork
			? ($userWorkspaces.find((w) => w.id === fork.parent_workspace_id)?.name ??
					fork.parent_workspace_id)
			: undefined
	)
</script>

{#if fork}
	<div
		class="shrink-0 border-b bg-surface-secondary"
		style:padding-left="{leftInset}rem"
		data-testid="git-model-fork-strip"
	>
		<div class="flex items-center gap-2 px-4 h-10 min-w-0 text-xs">
			<Badge color="blue" small icon={{ icon: GitFork, position: 'left' }}>Fork</Badge>
			<span class="font-semibold text-emphasis truncate" data-testid="git-model-fork-strip-name"
				>{fork.title}</span
			>
			<GitBranchLabel branch={fork.branch} class="min-w-0" />
			<span class="text-hint">·</span>
			<span class="text-secondary truncate" title="This fork is a copy of {liveName}"
				>Live is not changed until your review is merged</span
			>
			{#if $workspaceStore}
				<div class="ml-auto flex items-center gap-3">
					<GitSaveState workspace={$workspaceStore} />
					{#if review}
						<a
							href="/review?workspace={encodeURIComponent($workspaceStore)}"
							class="inline-flex items-center gap-1.5 whitespace-nowrap"
							data-testid="git-model-strip-review"
						>
							{reviewLabel}
							<span class="font-mono text-2xs text-secondary">#{review.number}</span>
						</a>
					{:else if review === null}
						<Button
							variant="accent"
							unifiedSize="sm"
							onclick={() => askDialog?.open()}
							data-testid="git-model-strip-ask-review"
						>
							Ask for review
						</Button>
					{/if}
				</div>
				<AskForReviewDialog bind:this={askDialog} workspace={$workspaceStore} />
			{/if}
		</div>
	</div>
{/if}
