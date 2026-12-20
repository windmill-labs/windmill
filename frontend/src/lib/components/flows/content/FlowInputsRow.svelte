<!--
@component
The flow's inputs as a row of Flow details, in place of their own card: the label with the
options beside it, the fields in the row's value column. Takes the props FlowCard takes.
-->
<script lang="ts">
	import type { Snippet } from 'svelte'
	import { TextCursorInput } from 'lucide-svelte'

	let {
		subtitle,
		action,
		children
	}: {
		noEditor?: boolean
		title?: string
		subtitle?: string
		action?: Snippet
		children?: Snippet
	} = $props()
</script>

<div class="flex min-w-0 items-start gap-2 px-1 text-xs">
	<div class="flex h-7 shrink-0 items-center gap-2">
		<TextCursorInput size={14} class="shrink-0 text-secondary" />
		<span class="flex w-20 items-center gap-1 text-secondary">
			Inputs
			{@render action?.()}
		</span>
	</div>
	<div class="min-w-0 grow pt-1">
		{#if subtitle}
			<p class="pb-2 text-2xs text-secondary">{subtitle}</p>
		{/if}
		{@render children?.()}
	</div>
</div>
