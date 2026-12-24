<script lang="ts">
	import { Badge, Button } from '$lib/components/common'
	import TextInput from '$lib/components/text_input/TextInput.svelte'
	import TimeAgo from '$lib/components/TimeAgo.svelte'
	import {
		CheckCircle2,
		CircleDashed,
		ExternalLink,
		GitCommitHorizontal,
		GitMerge,
		Loader2,
		XCircle
	} from 'lucide-svelte'
	import { GitModelService, type GitModelDeployItem, type GitModelReviewComment } from '$lib/gen'
	import DiffDrawer from '$lib/components/DiffDrawer.svelte'
	import { getItemValue } from '$lib/utils_workspace_deploy'
	import type { Kind } from '$lib/utils_deployable'
	import type { Value } from '$lib/utils'
	import { sendUserToast } from '$lib/toast'
	import { resource } from 'runed'
	import GitBranchLabel from './GitBranchLabel.svelte'
	import ReviewCommentCard from './ReviewCommentCard.svelte'
	import AskForReviewDialog from './AskForReviewDialog.svelte'
	import DeployPanel from './DeployPanel.svelte'
	import { gitModelState, refreshGitModel } from './gitModel.svelte'
	import {
		errorText,
		gitModelReview,
		reloadGitModelReview,
		reviewStage,
		setGitModelReview
	} from './gitModelReview.svelte'

	interface Props {
		workspace: string
	}

	let { workspace }: Props = $props()

	const model = $derived(gitModelState(workspace))
	const fork = $derived(model?.fork ?? undefined)
	const review = $derived(fork ? gitModelReview(workspace) : undefined)

	const openReviews = resource(
		() => (model && !model.fork && model.enabled ? workspace : undefined),
		(ws) => (ws ? GitModelService.listGitModelReviews({ workspace: ws }) : Promise.resolve([]))
	)

	let comment = $state('')
	let busy: 'comment' | 'approve' | 'changes' | 'merge' | 'retry' | 'revert' | undefined =
		$state(undefined)
	const archived = $derived(fork?.state === 'archived')
	const toApply = $derived((review?.merge_items ?? []).filter((i) => i.action !== 'keep'))
	const notCarried = $derived(
		(review?.merge_items ?? []).filter((i) => i.action === 'keep' && i.note)
	)

	async function deployAction(kind: 'merge' | 'retry' | 'revert') {
		if (!review) return
		// The merge is pinned to the head shown: the server refuses it once the head moved.
		const expected_head_sha = review.head_sha
		busy = kind
		try {
			const r =
				kind === 'merge'
					? await GitModelService.mergeGitModelReview({
							workspace,
							requestBody: { expected_head_sha }
						})
					: kind === 'retry'
						? await GitModelService.retryGitModelDeploy({ workspace })
						: await GitModelService.revertGitModelMerge({ workspace })
			setGitModelReview(workspace, r)
			if (r?.deploy?.state === 'deployed') await refreshGitModel(workspace)
		} catch (e) {
			sendUserToast(errorText(e), true)
			await reloadGitModelReview(workspace)
		} finally {
			busy = undefined
		}
	}
	let askDialog: AskForReviewDialog | undefined = $state()

	type Comment = GitModelReviewComment
	const groups = $derived.by(() => {
		const out: { key: string; label: string; comments: Comment[] }[] = []
		for (const c of review?.comments ?? []) {
			const key = c.anchor_path ? `${c.anchor_kind}:${c.anchor_path}` : ''
			let g = out.find((g) => g.key === key)
			if (!g) {
				g = {
					key,
					label: c.anchor_path ? `${c.anchor_kind} ${c.anchor_path}` : 'On the whole review',
					comments: []
				}
				out.push(g)
			}
			g.comments.push(c)
		}
		// The general conversation first, then one group per item.
		return out.sort((a, b) => (a.key === '' ? -1 : b.key === '' ? 1 : a.key.localeCompare(b.key)))
	})

	const stateBadge = $derived(review ? reviewStage(review) : { text: '', color: 'gray' as const })

	async function act(kind: 'comment' | 'approve' | 'changes') {
		if (!review) return
		// The decision is bound to the head shown: the server refuses it once the head moved.
		const head_sha = review.head_sha
		busy = kind
		try {
			const r =
				kind === 'comment'
					? await GitModelService.commentOnGitModelReview({
							workspace,
							requestBody: { body: comment.trim() }
						})
					: kind === 'approve'
						? await GitModelService.approveGitModelReview({
								workspace,
								requestBody: { head_sha }
							})
						: await GitModelService.requestChangesOnGitModelReview({
								workspace,
								requestBody: comment.trim() ? { head_sha, body: comment.trim() } : { head_sha }
							})
			setGitModelReview(workspace, r)
			if (kind !== 'approve') comment = ''
		} catch (e) {
			sendUserToast(errorText(e), true)
			if ((e as { status?: number })?.status === 409) await reloadGitModelReview(workspace)
		} finally {
			busy = undefined
		}
	}

	function shortSha(sha: string) {
		return sha.slice(0, 7)
	}
	/** The commit's page on the host, next to the pull request (`…/pull/12` → `…/commit/<sha>`). */
	function commitUrl(sha: string): string | undefined {
		return review?.url.match(/^(.*)\/pull\/\d+\/?$/)?.[1].concat(`/commit/${sha}`)
	}

	const DIFFABLE = ['script', 'flow', 'app', 'raw_app', 'resource']
	let diffDrawer: DiffDrawer | undefined = $state()
	let diffIsFlow = $state(false)
	async function showDiff(item: GitModelDeployItem) {
		if (!review || !diffDrawer) return
		const live = review.live_workspace_id
		diffIsFlow = item.kind === 'flow'
		const token = diffDrawer.beginOpening()
		diffDrawer.openDrawer(token)
		const [original, current] = await Promise.all([
			item.action === 'create' ? {} : getItemValue(item.kind as Kind, item.path, live),
			item.action === 'delete' ? {} : getItemValue(item.kind as Kind, item.path, workspace)
		])
		if (!diffDrawer.ownsOpening(token)) return
		diffDrawer.setDiff(
			{
				mode: 'simple',
				original: original as Value,
				current: current as Value,
				title: `${item.name}: live → this review`
			},
			token
		)
	}
	function firstLine(message: string) {
		return message.split('\n')[0]
	}
</script>

{#snippet checkIcon(state: string)}
	{#if state === 'success'}
		<CheckCircle2 size={14} class="text-green-600 shrink-0" />
	{:else if state === 'pending'}
		<CircleDashed size={14} class="text-yellow-600 shrink-0" />
	{:else}
		<XCircle size={14} class="text-red-600 shrink-0" />
	{/if}
{/snippet}

<div class="w-full max-w-6xl mx-auto px-6 py-8 flex flex-col gap-6" data-testid="review-page">
	{#if model === undefined || (fork && review === undefined)}
		<Loader2 size={16} class="animate-spin" />
	{:else if !fork}
		<div class="flex flex-col gap-3">
			<h1 class="text-2xl font-semibold text-emphasis">Open reviews</h1>
			{#if openReviews.current === undefined}
				<Loader2 size={16} class="animate-spin" />
			{:else if openReviews.current.length === 0}
				<p class="text-sm text-secondary">No fork of this workspace is waiting for review.</p>
			{:else}
				<div class="rounded-md border divide-y" data-testid="open-reviews">
					{#each openReviews.current as r (r.fork_workspace_id)}
						<a
							href="/review?fork={encodeURIComponent(r.fork_workspace_id)}"
							class="flex items-center gap-2 px-3 py-2 text-xs hover:bg-surface-hover"
						>
							<span class="text-emphasis font-medium">{r.title}</span>
							<span class="font-mono text-2xs text-secondary">#{r.number}</span>
							<span class="ml-auto text-secondary">{r.requested_by_name}</span>
						</a>
					{/each}
				</div>
			{/if}
		</div>
	{:else if review === null}
		<div class="flex flex-col gap-3 items-start">
			<h1 class="text-2xl font-semibold text-emphasis">{fork.title}</h1>
			<p class="text-sm text-secondary">
				This fork has not asked for review yet. Live does not change until a review is merged.
			</p>
			{#if !archived}
				<Button variant="accent" unifiedSize="md" onclick={() => askDialog?.open()}>
					Ask for review
				</Button>
			{/if}
		</div>
		<AskForReviewDialog bind:this={askDialog} {workspace} />
	{:else if review}
		<div class="flex flex-col gap-2">
			<h1 class="text-2xl font-semibold text-emphasis" data-testid="review-title">
				{review.title}
			</h1>
			<div class="flex items-center gap-2 flex-wrap text-xs text-secondary">
				<Badge color={stateBadge.color} data-testid="review-state">{stateBadge.text}</Badge>
				<span class="text-emphasis font-medium">{review.requested_by_name}</span>
				<span>asked for review</span>
				<TimeAgo date={review.requested_at} />
				<span class="text-hint">·</span>
				<GitBranchLabel branch={review.branch} /> into <GitBranchLabel
					branch={review.base_branch}
				/>
				<a
					href={review.url}
					target="_blank"
					rel="noopener noreferrer"
					class="inline-flex items-center gap-0.5 font-mono text-2xs"
					data-testid="review-pr-link"
				>
					#{review.number}
					<ExternalLink size={11} />
				</a>
			</div>
		</div>
		{#if review.deploy}
			<DeployPanel
				deploy={review.deploy}
				busy={busy === 'retry' || busy === 'revert' ? busy : undefined}
				onRetry={() => deployAction('retry')}
				onRevert={() => deployAction('revert')}
				{commitUrl}
			/>
		{/if}
		{#if review.state === 'closed'}
			<div
				class="flex items-center gap-3 rounded-md border p-3 text-xs"
				data-testid="review-closed"
			>
				<span class="text-emphasis font-medium">Review closed on GitHub</span>
				<span class="text-secondary"
					>Live did not change. Its comments stay below. Reopen it on GitHub, or ask again.</span
				>
				<Button
					variant="default"
					unifiedSize="sm"
					wrapperClasses="ml-auto"
					onclick={() => askDialog?.open()}
				>
					Ask for review
				</Button>
			</div>
			<AskForReviewDialog bind:this={askDialog} {workspace} />
		{/if}

		<div class="grid grid-cols-1 lg:grid-cols-[1fr_20rem] gap-6 items-start">
			<div class="flex flex-col gap-6 min-w-0">
				<section class="flex flex-col gap-2">
					<h2 class="text-sm font-semibold text-emphasis">Conversation</h2>
					{#if review.body}
						<div class="rounded-md border p-3 text-xs whitespace-pre-wrap text-primary">
							{review.body}
						</div>
					{/if}
					{#if groups.length === 0}
						<p class="text-xs text-secondary">
							No comments yet. Comments written on GitHub show here within a few seconds.
						</p>
					{/if}
					{#each groups as g (g.key)}
						<div class="flex flex-col gap-2" data-testid="review-comment-group">
							<div class="text-xs font-semibold text-secondary">{g.label}</div>
							{#each g.comments as c (c.id)}
								<ReviewCommentCard comment={c} />
							{/each}
						</div>
					{/each}
					{#if review.state === 'open'}
						<div class="flex flex-col gap-2 pt-2">
							<TextInput
								bind:value={comment}
								underlyingInputEl="textarea"
								unifiedHeight={false}
								inputProps={{
									rows: 3,
									placeholder: 'Write a comment. It is posted on the pull request too.',
									disabled: !!busy,
									'data-testid': 'review-comment-input'
								}}
							/>
							<div class="flex justify-end">
								<Button
									variant="default"
									unifiedSize="sm"
									loading={busy === 'comment'}
									disabled={!!busy || !comment.trim()}
									onclick={() => act('comment')}
									data-testid="review-comment-submit"
								>
									Comment
								</Button>
							</div>
						</div>
					{/if}
				</section>

				<section class="flex flex-col gap-2">
					<h2 class="text-sm font-semibold text-emphasis">
						Changes <span class="text-secondary font-normal"
							>{review.commits.length}
							{review.commits.length === 1 ? 'deploy' : 'deploys'}</span
						>
					</h2>
					{#if review.state === 'open' && toApply.length > 0}
						<div class="rounded-md border divide-y" data-testid="review-changed-items">
							{#each toApply as item (item.kind + item.path)}
								<div class="flex items-center gap-2 px-3 py-1.5 text-xs">
									<span class="text-secondary w-14 shrink-0"
										>{item.action === 'create'
											? 'New'
											: item.action === 'delete'
												? 'Deleted'
												: 'Changed'}</span
									>
									<span class="text-primary font-medium truncate">{item.name}</span>
									<span class="font-mono text-2xs text-secondary truncate" title={item.path}
										>{item.path}</span
									>
									{#if DIFFABLE.includes(item.kind)}
										<Button
											variant="subtle"
											unifiedSize="xs"
											wrapperClasses="ml-auto"
											onclick={() => showDiff(item)}
											data-testid="review-item-diff"
										>
											Diff
										</Button>
									{/if}
								</div>
							{/each}
						</div>
					{/if}
					<div class="rounded-md border divide-y" data-testid="review-commits">
						{#each review.commits as c (c.sha)}
							<div class="flex items-center gap-2 px-3 py-2 text-xs">
								<GitCommitHorizontal size={14} class="text-secondary shrink-0" />
								<span class="text-primary truncate">{firstLine(c.message)}</span>
								<span class="text-secondary whitespace-nowrap">{c.author}</span>
								{#if commitUrl(c.sha)}
									<a
										href={commitUrl(c.sha)}
										target="_blank"
										rel="noopener noreferrer"
										class="ml-auto font-mono text-2xs"
										title={c.sha}
										data-testid="review-commit-link">{shortSha(c.sha)}</a
									>
								{:else}
									<span class="ml-auto font-mono text-2xs text-secondary" title={c.sha}
										>{shortSha(c.sha)}</span
									>
								{/if}
							</div>
						{/each}
					</div>
				</section>
			</div>

			<div class="flex flex-col gap-4">
				<section class="rounded-md border p-4 flex flex-col gap-3" data-testid="review-decision">
					<div class="flex items-center gap-2">
						{@render checkIcon(review.verdict.state)}
						<span class="text-sm font-semibold text-emphasis" data-testid="review-verdict"
							>{review.verdict.description}</span
						>
					</div>
					{#if review.approvals.length > 0}
						<ul class="flex flex-col gap-1 text-xs">
							{#each review.approvals as a, i (i)}
								<li class="flex items-center gap-1.5 {a.current ? '' : 'text-tertiary'}">
									<span class="font-medium">{a.name}</span>
									<span
										>{a.state === 'approved' ? 'approved' : 'requested changes'}{a.source === 'host'
											? ' on GitHub'
											: ''}</span
									>
									<span class="font-mono text-2xs">{shortSha(a.head_sha)}</span>
									{#if !a.current}<span>(an earlier version)</span>{/if}
								</li>
								{#if a.not_counted_reason}
									<li class="text-2xs text-secondary pl-3" data-testid="review-not-counted">
										{a.not_counted_reason}
									</li>
								{/if}
							{/each}
						</ul>
					{/if}
					<div class="text-xs text-secondary">
						Reviewer{review.reviewers.length === 1 ? '' : 's'}:
						{review.reviewers.map((r) => r.name).join(', ')}
					</div>
					{#if review.can_decide}
						<div class="flex gap-2">
							<Button
								variant="accent"
								unifiedSize="sm"
								loading={busy === 'approve'}
								disabled={!!busy}
								onclick={() => act('approve')}
								data-testid="review-approve"
							>
								Approve
							</Button>
							<Button
								variant="default"
								unifiedSize="sm"
								loading={busy === 'changes'}
								disabled={!!busy}
								onclick={() => act('changes')}
								data-testid="review-request-changes"
							>
								Request changes
							</Button>
						</div>
					{/if}
					{#if !review.deploy && review.state === 'merged' && review.merge_blocked_reason}
						<span class="text-2xs text-secondary pt-1 border-t" data-testid="review-merged-outside"
							>{review.merge_blocked_reason}</span
						>
					{/if}
					{#if !review.deploy && review.state === 'open'}
						<div class="flex flex-col gap-1 pt-1 border-t">
							<Button
								variant={review.can_merge ? 'accent' : 'default'}
								unifiedSize="sm"
								disabled={!review.can_merge || !!busy}
								loading={busy === 'merge'}
								startIcon={{ icon: GitMerge }}
								onclick={() => deployAction('merge')}
								data-testid="review-merge"
							>
								Merge and deploy to live
							</Button>
							{#if !review.can_merge}
								<span class="text-2xs text-secondary" data-testid="review-merge-reason"
									>{review.merge_blocked_reason}</span
								>
							{/if}
							{#if toApply.length > 0 || review.hidden_items > 0}
								<div class="flex flex-col gap-0.5 pt-1" data-testid="review-merge-items">
									<span class="text-2xs text-secondary">When merged, live gets:</span>
									{#each toApply as item (item.kind + item.path)}
										<span class="text-2xs text-primary truncate" title={item.path}
											>{item.action === 'create'
												? 'New'
												: item.action === 'delete'
													? 'Deleted'
													: 'Changed'}
											{item.kind}
											{item.name}</span
										>
									{/each}
									{#if review.hidden_items > 0}
										<span class="text-2xs text-secondary" data-testid="review-merge-hidden"
											>{toApply.length > 0 ? 'and ' : ''}{review.hidden_items}
											{review.hidden_items === 1 ? 'item' : 'items'} you cannot see</span
										>
									{/if}
								</div>
							{/if}
							{#if notCarried.length > 0}
								<div class="flex flex-col gap-0.5 pt-1" data-testid="review-merge-not-carried">
									<span class="text-2xs text-secondary">Not in this merge:</span>
									{#each notCarried as item (item.kind + item.path)}
										<span class="text-2xs text-primary" title={item.path}
											>{item.name}: <span class="text-secondary">{item.note}</span></span
										>
									{/each}
								</div>
							{/if}
						</div>
					{/if}
				</section>

				<section class="rounded-md border p-4 flex flex-col gap-2" data-testid="review-checks">
					<h2 class="text-xs font-semibold text-emphasis">Checks</h2>
					{#if review.checks.length === 0}
						<span class="text-xs text-secondary">No checks yet</span>
					{/if}
					{#each review.checks as c (c.name)}
						<div class="flex items-start gap-1.5 text-xs">
							{@render checkIcon(c.state)}
							<div class="flex flex-col min-w-0">
								<span class="text-primary">{c.name}</span>
								{#if c.description}<span class="text-2xs text-secondary">{c.description}</span>{/if}
							</div>
						</div>
					{/each}
				</section>

				<section class="rounded-md border p-4 flex flex-col gap-1 text-xs">
					<h2 class="text-xs font-semibold text-emphasis">Pull request</h2>
					<div class="flex items-center gap-1.5">
						<span class="font-mono">#{review.number}</span>
						<span class="text-secondary">{review.state}</span>
						<span class="text-hint">·</span>
						<span class="font-mono text-2xs text-secondary truncate">{review.repository}</span>
					</div>
					<a
						href={review.url}
						target="_blank"
						rel="noopener noreferrer"
						class="inline-flex items-center gap-1"
					>
						Open on GitHub <ExternalLink size={12} />
					</a>
				</section>
			</div>
		</div>
	{/if}
</div>
<DiffDrawer bind:this={diffDrawer} isFlow={diffIsFlow} />
