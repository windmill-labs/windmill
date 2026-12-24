import { createSubscriber } from 'svelte/reactivity'
import {
	GitModelService,
	type GitModelReview as Nullable,
	type GitModelReviewComment
} from '$lib/gen'

export type GitModelReview = NonNullable<Nullable>

// `null` is "no review yet", `undefined` is "not read yet".
const reviews: Record<string, GitModelReview | null> = $state({})
const watchers = new Map<string, () => void>()
// The server reads the pull request every 5 s; reading it as often shows a GitHub comment within
// a few seconds of being written.
const REVIEW_POLL_MS = 4000

async function loadReview(workspace: string): Promise<void> {
	try {
		reviews[workspace] = (await GitModelService.getGitModelReview({ workspace })) ?? null
	} catch {
		// Kept as last read: the next poll tries again.
	}
}

/**
 * The review of the fork `workspace`, kept fresh while something on the page reads it.
 * Undefined until the first answer; null when the fork has not asked for review.
 */
export function gitModelReview(workspace: string | undefined): GitModelReview | null | undefined {
	if (!workspace) return undefined
	let watch = watchers.get(workspace)
	if (!watch) {
		watch = createSubscriber(() => {
			loadReview(workspace)
			const timer = setInterval(() => loadReview(workspace), REVIEW_POLL_MS)
			return () => clearInterval(timer)
		})
		watchers.set(workspace, watch)
	}
	watch()
	return reviews[workspace]
}

/** Reads the review again now, for every reader. */
export function reloadGitModelReview(workspace: string): Promise<void> {
	return loadReview(workspace)
}

/** Records the review an action answered with, so every reader shows it at once. */
export function setGitModelReview(workspace: string, review: GitModelReview | null): void {
	reviews[workspace] = review
}

/** The comments of `review` on one item, oldest first. */
export function itemComments(
	review: GitModelReview | null | undefined,
	kind: string,
	path: string | undefined
): GitModelReviewComment[] {
	if (!review || !path) return []
	return review.comments.filter((c) => c.anchor_kind === kind && c.anchor_path === path)
}

/** The name a comment shows: the Windmill user's, or the GitHub login of one written there. */
export function commentAuthor(c: GitModelReviewComment): string {
	if (c.author_name) return c.author_name
	if (c.host_author) return `@${c.host_author}`
	return c.author
}

export type ReviewStage = {
	text: string
	color: 'blue' | 'green' | 'red' | 'violet' | 'gray'
}

/** Where a review stands, from asked to deployed in live, as one short label. */
export function reviewStage(review: GitModelReview): ReviewStage {
	switch (review.deploy?.state) {
		case 'merging':
			return { text: 'Merging', color: 'violet' }
		case 'reverting':
			return { text: 'Reverting', color: 'gray' }
		case 'revert_failed':
			return { text: 'Revert not recorded', color: 'red' }
		case 'merged':
		case 'deploying':
			return { text: 'Merged, deploying', color: 'violet' }
		case 'deployed':
			return { text: 'Deployed', color: 'green' }
		case 'failed':
			return { text: 'Deploy failed', color: 'red' }
		case 'reverted':
			return { text: 'Merge reverted', color: 'gray' }
	}
	if (review.state === 'merged') return { text: 'Merged', color: 'violet' }
	if (review.state === 'closed') return { text: 'Review closed', color: 'gray' }
	if (review.verdict.state === 'success') return { text: 'Approved', color: 'green' }
	if (review.verdict.state === 'failure') return { text: 'Changes requested', color: 'red' }
	return { text: 'In review', color: 'blue' }
}

export function errorText(e: any): string {
	return e?.body ?? e?.message ?? String(e)
}
