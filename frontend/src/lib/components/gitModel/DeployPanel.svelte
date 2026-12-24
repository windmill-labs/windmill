<script lang="ts">
	import { Alert } from '$lib/components/common'
	import TimeAgo from '$lib/components/TimeAgo.svelte'
	import { ExternalLink, Loader2, RotateCcw, Undo2 } from 'lucide-svelte'
	import type { GitModelDeploy, GitModelDeployItem } from '$lib/gen'

	interface Props {
		deploy: NonNullable<GitModelDeploy>
		busy: 'retry' | 'revert' | undefined
		onRetry: () => void
		onRevert: () => void
		/** The commit's page on the host, when it has one. */
		commitUrl?: (sha: string) => string | undefined
	}

	let { deploy, busy, onRetry, onRevert, commitUrl }: Props = $props()

	const short = (sha: string | null | undefined) => (sha ?? '').slice(0, 7)
	const changed = $derived(deploy.items.filter((i) => i.action !== 'keep'))
	const retryAction = $derived({
		label: 'Retry',
		onClick: onRetry,
		variant: 'accent' as const,
		startIcon: { icon: RotateCcw },
		loading: busy === 'retry',
		disabled: !!busy
	})
	const revertAction = $derived({
		label: deploy.state === 'revert_failed' ? 'Finish revert' : 'Revert',
		onClick: onRevert,
		startIcon: { icon: Undo2 },
		loading: busy === 'revert',
		disabled: !!busy
	})
	const failedActions = $derived(
		deploy.can_act ? [...(deploy.can_retry ? [retryAction] : []), revertAction] : []
	)

	function verb(i: GitModelDeployItem) {
		return i.action === 'create' ? 'added' : i.action === 'delete' ? 'removed' : 'updated'
	}
</script>

<section class="flex flex-col gap-2" data-testid="review-deploy" data-state={deploy.state}>
	{#if deploy.state === 'merging'}
		<div class="flex items-center gap-2 rounded-md border p-3 text-xs">
			<Loader2 size={14} class="animate-spin text-secondary" />
			<span class="text-emphasis font-medium">Merging on GitHub</span>
			<span class="text-secondary"
				>Deploys in this fork wait until the merge is done. Live still runs <span class="font-mono"
					>{short(deploy.previous_live_sha) || 'its previous version'}</span
				>.</span
			>
		</div>
	{:else if deploy.state === 'reverting'}
		<div class="flex items-center gap-2 rounded-md border p-3 text-xs">
			<Loader2 size={14} class="animate-spin text-secondary" />
			<span class="text-emphasis font-medium">Reverting the merge on GitHub</span>
		</div>
	{:else if deploy.state === 'revert_failed'}
		<Alert type="error" title="Revert not recorded" actions={failedActions}>
			<div class="flex flex-col gap-1">
				<span data-testid="review-deploy-error">{deploy.error}</span>
				<span
					>{deploy.live_name} did not change. Finish revert records the revert GitHub already has.</span
				>
			</div>
		</Alert>
	{:else if deploy.state === 'merged' || deploy.state === 'deploying'}
		<div class="flex items-center gap-2 rounded-md border p-3 text-xs">
			<Loader2 size={14} class="animate-spin text-secondary" />
			<span class="text-emphasis font-medium">Merged, deploying to {deploy.live_name}</span>
			<span class="text-secondary"
				>All items go live together, or none does. Live still runs <span class="font-mono"
					>{short(deploy.previous_live_sha) || 'its previous version'}</span
				>.</span
			>
		</div>
	{:else if deploy.state === 'deployed'}
		<Alert type="success" title="Deployed to {deploy.live_name}">
			Live is at {#if deploy.merge_sha && commitUrl?.(deploy.merge_sha)}<a
					href={commitUrl(deploy.merge_sha)}
					target="_blank"
					rel="noopener noreferrer"
					class="font-mono"
					data-testid="review-live-sha">{short(deploy.merge_sha)}</a
				>{:else}<span class="font-mono" data-testid="review-live-sha"
					>{short(deploy.merge_sha)}</span
				>{/if}
			since <TimeAgo date={deploy.finished_at ?? deploy.started_at} />. This fork is archived.
		</Alert>
	{:else if deploy.state === 'failed'}
		<Alert type="error" title="Deploy failed, nothing applied" actions={failedActions}>
			<div class="flex flex-col gap-1">
				<span data-testid="review-deploy-error">{deploy.error}</span>
				<span
					>The review is merged on GitHub as <span class="font-mono">{short(deploy.merge_sha)}</span
					>, but {deploy.live_name} still runs
					<span class="font-mono">{short(deploy.previous_live_sha) || 'its previous version'}</span
					>. {deploy.can_retry
						? 'Retry applies the same reviewed versions again; deploys made in this fork since then go into a new review.'
						: 'A later merge is deployed, so this one is not retried.'} Revert puts the repository back
					as live runs it; this fork stays, with your work.</span
				>
				{#if !deploy.can_act}
					<span
						>Who asked for this review, or an admin of {deploy.live_name}, retries or reverts.</span
					>
				{/if}
			</div>
		</Alert>
	{:else if deploy.state === 'reverted'}
		<Alert type="info" title="Merge reverted: live did not change">
			The repository is back to what {deploy.live_name} runs{#if deploy.revert_pr_number}, through
				<a
					href={deploy.revert_url ?? '#'}
					target="_blank"
					rel="noopener noreferrer"
					class="inline-flex items-center gap-0.5 font-mono"
					>#{deploy.revert_pr_number}<ExternalLink size={11} /></a
				>{/if}. This fork is still open with your work.
		</Alert>
	{/if}
	{#if changed.length > 0 || deploy.hidden_items > 0}
		<ul class="flex flex-col gap-0.5 text-xs text-secondary" data-testid="review-deploy-items">
			{#each changed as i (i.kind + i.path)}
				<li>
					<span class="text-primary">{i.name}</span>
					{deploy.state === 'deployed' ? verb(i) : `to be ${verb(i)}`}
					<span class="font-mono text-2xs">{i.path}</span>
				</li>
			{/each}
			{#if deploy.hidden_items > 0}
				<li data-testid="review-deploy-hidden">
					{changed.length > 0 ? 'and ' : ''}{deploy.hidden_items}
					{deploy.hidden_items === 1 ? 'item' : 'items'} you cannot see
				</li>
			{/if}
		</ul>
	{/if}
</section>
