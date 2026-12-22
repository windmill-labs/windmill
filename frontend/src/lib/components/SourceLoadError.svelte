<!--
@component
Shown in place of a linked script, flow or agent that could not be loaded.
-->
<script module lang="ts">
	import { ApiError } from '$lib/gen'

	export type SourceLoadFailure = 'missing' | 'failed'

	export function sourceLoadFailure(error: unknown): SourceLoadFailure {
		return error instanceof ApiError && error.status === 404 ? 'missing' : 'failed'
	}
</script>

<script lang="ts">
	import { Button } from '$lib/components/common'

	interface Props {
		failure: SourceLoadFailure
		/** What failed to load, as in "this Hub flow". */
		kind: string
		path: string
		onRetry: () => void
		onRemove?: () => void
	}

	let { failure, kind, path, onRetry, onRemove }: Props = $props()
</script>

<div class="flex flex-col items-center justify-center gap-3 p-4 text-center">
	<div role="alert" class="flex max-w-full flex-col gap-1 text-xs">
		<span class="font-semibold text-emphasis">
			{failure === 'missing' ? `This ${kind} wasn’t found` : `Couldn’t load this ${kind}`}
		</span>
		<span class="break-words text-secondary">
			{#if failure === 'missing'}
				{path} may have been deleted or moved, or you may not have access to it.
			{:else}
				{path} may still exist. Check your connection and try again.
			{/if}
		</span>
	</div>
	<div class="flex items-center gap-2">
		<Button variant="default" unifiedSize="sm" onClick={onRetry}>Try again</Button>
		{#if failure === 'missing' && onRemove}
			<Button variant="subtle" unifiedSize="sm" onClick={onRemove}>Remove from app</Button>
		{/if}
	</div>
</div>
