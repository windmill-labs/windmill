<script lang="ts">
	import { Badge } from './common'
	import type { BadgeColor } from './common'
	import {
		GitMerge,
		GitPullRequest,
		GitPullRequestClosed,
		GitPullRequestDraft
	} from 'lucide-svelte'
	import {
		fetchForkPullRequest,
		logForkGit,
		type ForkPrBadgePlace,
		type ForkPullRequest
	} from '$lib/forkPullRequests'

	interface Props {
		/** The fork or dev workspace whose branch the pull request comes from. */
		workspace: string
		place: ForkPrBadgePlace
	}

	let { workspace, place }: Props = $props()

	let pr: ForkPullRequest | undefined = $state(undefined)
	// Each answer costs the git host calls: a long workspace list asks only for the rows shown.
	let seen = $state(false)

	function onceSeen(node: HTMLElement) {
		const observer = new IntersectionObserver((entries) => {
			if (entries.some((e) => e.isIntersecting)) {
				seen = true
				observer.disconnect()
			}
		})
		observer.observe(node)
		return () => observer.disconnect()
	}

	$effect(() => {
		const ws = workspace
		pr = undefined
		if (!seen) return
		fetchForkPullRequest(ws).then((found) => {
			if (ws === workspace) pr = found
		})
	})

	const look: Record<ForkPullRequest['state'], { color: BadgeColor; icon: any; label: string }> = {
		open: { color: 'green', icon: GitPullRequest, label: 'open' },
		draft: { color: 'gray', icon: GitPullRequestDraft, label: 'draft' },
		merged: { color: 'violet', icon: GitMerge, label: 'merged' },
		closed: { color: 'red', icon: GitPullRequestClosed, label: 'closed' }
	}
</script>

<span {@attach onceSeen} class="inline-flex">
	{#if pr}
		{@const l = look[pr.state]}
		<Badge
			color={l.color}
			small
			clickable
			href={pr.url}
			target="_blank"
			rel="noopener noreferrer"
			onclick={() => pr && logForkGit(workspace, 'pr_open', `${place}:${pr.state}`)}
			title="Pull request #{pr.number} ({l.label}) from {pr.branch} into {pr.base}: {pr.title}"
		>
			<l.icon class="w-3 h-3 inline" />
			#{pr.number}
			{l.label}
		</Badge>
	{/if}
</span>
