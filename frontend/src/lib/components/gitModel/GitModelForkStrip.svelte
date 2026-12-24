<script lang="ts">
	import { page } from '$app/state'
	import { Badge, Button } from '$lib/components/common'
	import { GitFork } from 'lucide-svelte'
	import { userWorkspaces, workspaceStore } from '$lib/stores'
	import GitSaveState from './GitSaveState.svelte'
	import { deployAwaitingPush, gitModelPushes, gitModelState } from './gitModel.svelte'
	import { gitModelReview, reviewStage } from './gitModelReview.svelte'
	import AskForReviewDialog from './AskForReviewDialog.svelte'

	interface Props {
		/** Width in rem of the navigation rail the page column runs under. */
		leftInset?: number
	}

	let { leftInset = 0 }: Props = $props()

	const fork = $derived(gitModelState($workspaceStore ?? undefined)?.fork ?? undefined)
	const review = $derived(fork ? gitModelReview($workspaceStore ?? undefined) : undefined)
	const reviewLabel = $derived(review ? reviewStage(review).text : '')
	const archived = $derived(fork?.state === 'archived')
	const pushes = $derived(fork ? gitModelPushes($workspaceStore ?? undefined) : undefined)
	// A pull request needs a commit on the branch: a deploy that changed nothing makes none.
	const hasCommit = $derived(!!pushes?.some((p) => p.sha))
	const saving = $derived(
		!!pushes?.some((p) => p.state === 'pending') ||
			deployAwaitingPush($workspaceStore ?? '', pushes)
	)
	// The editors carry their own accent (Deploy to fork); elsewhere asking is the next step.
	const inEditor = $derived(/\/(flows|scripts|apps|apps_raw)\/(edit|add)\//.test(page.url.pathname))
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
			<span
				class="font-semibold text-emphasis truncate shrink-0 max-w-64"
				title={fork.title}
				data-testid="git-model-fork-strip-name">{fork.title}</span
			>
			<span class="text-hint">·</span>
			{#if archived}
				<span class="text-secondary truncate" data-testid="git-model-strip-archived"
					>Archived: its review is merged and deployed to {liveName}</span
				>
			{:else}
				<span class="text-primary truncate" data-testid="git-model-strip-status"
					>{inEditor
						? 'Your copy. Live changes only after review.'
						: `Your copy of ${liveName}. Live does not change until your review is merged.`}</span
				>
			{/if}
			{#if $workspaceStore}
				<div class="ml-auto flex items-center gap-3 shrink-0">
					<GitSaveState workspace={$workspaceStore} branch={fork.branch} />
					{#if review}
						<a
							href="/review?workspace={encodeURIComponent($workspaceStore)}"
							class="inline-flex items-center gap-1.5 whitespace-nowrap"
							data-testid="git-model-strip-review"
						>
							{reviewLabel}
							<span class="font-mono text-2xs text-secondary">#{review.number}</span>
						</a>
					{:else if review === null && !archived}
						{#if hasCommit}
							<Button
								variant={inEditor ? 'default' : 'accent-secondary'}
								unifiedSize="sm"
								onclick={() => askDialog?.open()}
								data-testid="git-model-strip-ask-review"
							>
								Ask for review
							</Button>
						{:else if pushes}
							<span class="text-secondary" data-testid="git-model-strip-ask-review-reason"
								>{saving ? 'Saving to Git…' : 'Deploy a change to ask for review'}</span
							>
							<Button
								variant="default"
								unifiedSize="sm"
								disabled
								data-testid="git-model-strip-ask-review"
							>
								Ask for review
							</Button>
						{/if}
					{/if}
				</div>
				<AskForReviewDialog bind:this={askDialog} workspace={$workspaceStore} />
			{/if}
		</div>
	</div>
{/if}
