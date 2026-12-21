<script lang="ts">
	import { Skeleton } from '$lib/components/common'

	let { label, compact = false }: { label: string; compact?: boolean } = $props()
</script>

<!-- The default skeleton fade outlasts the page slide, so paint the rows on its first frame. -->
<div
	role="status"
	class="flex min-h-0 flex-col gap-1 overflow-hidden motion-reduce:[&_.animate-skeleton]:animate-none {compact
		? '[@media(max-height:544px)]:gap-0'
		: ''}"
>
	<span class="sr-only">{label}</span>
	{#each ['w-36', 'w-48', 'w-32', 'w-44', 'w-40', 'w-52'] as width (width)}
		<div
			class="flex h-9 shrink-0 items-center gap-2 px-3 {compact
				? '[@media(max-height:544px)]:h-7'
				: ''}"
		>
			<div class="w-4"><Skeleton mounted layout={[[1]]} /></div>
			<div class={width}><Skeleton mounted layout={[[0.75]]} /></div>
		</div>
	{/each}
</div>
