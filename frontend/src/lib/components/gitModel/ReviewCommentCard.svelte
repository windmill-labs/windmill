<script lang="ts">
	import { ExternalLink, Github } from 'lucide-svelte'
	import type { GitModelReviewComment } from '$lib/gen'
	import TimeAgo from '$lib/components/TimeAgo.svelte'
	import { commentAuthor } from './gitModelReview.svelte'

	interface Props {
		comment: GitModelReviewComment
		/** Names the item the comment is on, for a list that mixes items. */
		showItem?: boolean
	}

	let { comment, showItem = false }: Props = $props()

	const fromGitHub = $derived(!!comment.host_author)
</script>

<div class="rounded-md border bg-surface flex flex-col" data-testid="review-comment">
	<div
		class="flex items-center gap-1.5 flex-wrap px-3 py-2 text-xs bg-surface-secondary rounded-t-md"
	>
		<span class="font-semibold text-emphasis">{commentAuthor(comment)}</span>
		{#if showItem && comment.anchor_path}
			<span class="text-secondary">on</span>
			<span class="font-mono text-2xs text-primary">{comment.anchor_path}</span>
		{/if}
		{#if comment.part}
			<span class="text-secondary">step {comment.part}</span>
		{/if}
		{#if comment.line != undefined}
			<span class="text-secondary">line {comment.line}</span>
		{/if}
		{#if fromGitHub}
			<span class="inline-flex items-center gap-0.5 text-2xs text-tertiary">
				<Github size={11} /> from GitHub
			</span>
		{:else}
			<span class="text-2xs text-tertiary">in Windmill</span>
		{/if}
		<span class="text-2xs text-tertiary"><TimeAgo date={comment.created_at} /></span>
		{#if comment.host_url}
			<a
				href={comment.host_url}
				target="_blank"
				rel="noopener noreferrer"
				class="ml-auto inline-flex items-center gap-0.5 text-2xs"
				title="Open on GitHub"
			>
				Open on GitHub <ExternalLink size={11} />
			</a>
		{/if}
	</div>
	{#if comment.code_line != undefined}
		<div class="mx-3 mt-2 rounded border bg-surface-tertiary font-mono text-2xs overflow-x-auto">
			{#if comment.file_path}
				<div class="px-2 py-1 border-b text-secondary">{comment.file_path}</div>
			{/if}
			<div class="flex gap-3 px-2 py-1 whitespace-pre">
				<span class="text-tertiary select-none">{comment.line ?? ''}</span>
				<span class="text-primary">{comment.code_line}</span>
			</div>
		</div>
	{/if}
	<div class="px-3 py-2 text-xs text-primary whitespace-pre-wrap break-words">{comment.body}</div>
</div>
