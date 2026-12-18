<script lang="ts">
	import { Button, type ButtonType } from './common'
	import type { DiffSummary } from './diff_drawer'

	let {
		summary,
		unifiedSize,
		onclick
	}: {
		summary: DiffSummary
		unifiedSize: ButtonType.UnifiedSize
		onclick: () => void
	} = $props()
</script>

<Button variant="default" {unifiedSize} {onclick}>
	Diff
	{#if summary.counts}
		<span class="font-mono tabular-nums">
			<span class="text-green-600 dark:text-green-400">+{summary.counts.added}</span>
			<span class="text-red-600 dark:text-red-400">−{summary.counts.removed}</span>
		</span>
	{/if}
</Button>
