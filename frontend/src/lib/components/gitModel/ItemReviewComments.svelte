<script lang="ts">
	import { MessageSquare } from 'lucide-svelte'
	import { gitModelState } from './gitModel.svelte'
	import { gitModelReview, itemComments } from './gitModelReview.svelte'
	import ReviewCommentCard from './ReviewCommentCard.svelte'

	interface Props {
		workspace: string | undefined
		kind: 'script' | 'flow'
		path: string | undefined
	}

	let { workspace, kind, path }: Props = $props()

	// Only a Git model fork has a review; reading it elsewhere would poll for nothing.
	const isFork = $derived(!!gitModelState(workspace)?.fork)
	const review = $derived(isFork ? gitModelReview(workspace) : undefined)
	const comments = $derived(itemComments(review, kind, path))
</script>

{#if review && comments.length > 0}
	<div class="flex flex-col gap-2 mb-4" data-testid="item-review-comments">
		<div class="flex items-center gap-1.5 text-xs font-semibold text-emphasis">
			<MessageSquare size={14} />
			Review comments
			<a
				href="/review?workspace={encodeURIComponent(workspace ?? '')}"
				class="ml-auto font-normal text-2xs">Open the review #{review.number}</a
			>
		</div>
		{#each comments as c (c.id)}
			<ReviewCommentCard comment={c} />
		{/each}
	</div>
{/if}
