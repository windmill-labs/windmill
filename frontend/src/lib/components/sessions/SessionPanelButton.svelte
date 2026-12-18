<script lang="ts" module>
	import type { ChatJobsAttention } from '$lib/components/copilot/chat/shared'

	/** What the session panel's button says: drafts waiting to be deployed, the artifacts,
	 * and what the session's jobs most need said about them. */
	export type SessionPanelToken =
		| { kind: 'drafts'; count: number }
		| { kind: 'artifacts'; count: number }
		| { kind: 'jobs'; attention: ChatJobsAttention; count: number }
</script>

<script lang="ts">
	import { FilePen, SquareMenu } from 'lucide-svelte'
	import { Button } from '$lib/components/common'
	import RunningStatusIcon from '$lib/components/runs/RunningStatusIcon.svelte'

	// The button reads as the session's status line: each token in words, coloured as
	// the panel's rows colour it, with the panel's icon last.
	let {
		open,
		tokens,
		summary,
		onToggle
	}: {
		open: boolean
		tokens: SessionPanelToken[]
		/** Everything the session holds, in words, for the tooltip. */
		summary: string
		onToggle: () => void
	} = $props()

	const plural = (n: number, word: string) => `${n} ${word}${n === 1 ? '' : 's'}`

	const JOB_WORDS: Record<ChatJobsAttention, (n: number) => string> = {
		suspended: (n) => plural(n, 'approval'),
		running: (n) => `${n} running`,
		queued: (n) => `${n} queued`,
		failure: (n) => `${n} failed`,
		success: (n) => `${n} succeeded`
	}
	const JOB_DOTS: Record<Exclude<ChatJobsAttention, 'running'>, string> = {
		suspended: 'bg-violet-500 motion-safe:animate-pulse',
		queued: 'bg-orange-500',
		failure: 'bg-red-500',
		success: 'bg-green-500'
	}

	const title = $derived(
		open ? 'Hide session panel' : `Show session panel${summary ? `: ${summary}` : ''}`
	)
</script>

<Button
	variant={tokens.length > 0 ? 'default' : 'subtle'}
	unifiedSize="sm"
	{title}
	aria-label={title}
	aria-expanded={open}
	startIcon={tokens.length === 0 ? { icon: SquareMenu } : undefined}
	endIcon={tokens.length > 0 ? { icon: SquareMenu } : undefined}
	iconOnly={tokens.length === 0}
	onClick={onToggle}
>
	<span class="flex items-center gap-3 text-xs font-normal">
		{#each tokens as token (token.kind)}
			{#if token.kind === 'drafts'}
				<!-- The icon the session list marks a session's drafts with. -->
				<span class="flex items-center gap-1 text-indigo-600 dark:text-indigo-300">
					<FilePen class="size-3 shrink-0" aria-hidden="true" />
					{plural(token.count, 'draft')}
				</span>
			{:else if token.kind === 'artifacts'}
				<span class="text-secondary">{plural(token.count, 'artifact')}</span>
			{:else}
				<span class="flex items-center gap-1.5">
					{#if token.attention === 'running'}
						<!-- The running icon of the job rows, in their badge's colour. -->
						<span class="flex shrink-0 text-yellow-700 dark:text-yellow-300">
							<RunningStatusIcon size={12} />
						</span>
					{:else}
						<span class="size-[7px] shrink-0 rounded-full {JOB_DOTS[token.attention]}"></span>
					{/if}
					<span class={token.attention === 'failure' ? 'text-red-500' : 'text-secondary'}>
						{JOB_WORDS[token.attention](token.count)}
					</span>
				</span>
			{/if}
		{/each}
	</span>
</Button>
