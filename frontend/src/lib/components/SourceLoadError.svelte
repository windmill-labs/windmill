<!--
@component
Shown in place of a linked script, flow or agent that could not be loaded.
-->
<script module lang="ts">
	import { ApiError } from '$lib/gen'

	/** `missingVersion`: the source exists, but not the version it is locked to. */
	export type SourceLoadFailure = 'missing' | 'missingVersion' | 'failed'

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
		/** Moves the lock to the latest version. */
		onUpdate?: () => void
	}

	let { failure, kind, path, onRetry, onRemove, onUpdate }: Props = $props()
</script>

<div class="flex flex-col items-center justify-center gap-3 p-4 text-center">
	<div role="alert" class="flex max-w-full flex-col gap-1 text-xs">
		<span class="font-semibold text-emphasis">
			{#if failure === 'missing'}
				This {kind} wasn’t found
			{:else if failure === 'missingVersion'}
				The locked version wasn’t found
			{:else}
				Couldn’t load this {kind}
			{/if}
		</span>
		<span class="break-words text-secondary">
			{#if failure === 'missing'}
				{path} may have been deleted or moved, or you may not have access to it.
			{:else if failure === 'missingVersion'}
				The version of {path} this is locked to isn’t in this workspace.
			{:else}
				{path} may still exist. Check your connection and try again.
			{/if}
		</span>
	</div>
	<div class="flex items-center gap-2">
		<Button variant="default" unifiedSize="sm" onClick={onRetry}>Try again</Button>
		{#if failure === 'missingVersion' && onUpdate}
			<Button variant="default" unifiedSize="sm" onClick={onUpdate}>Update to latest hash</Button>
		{/if}
		{#if failure === 'missing' && onRemove}
			<Button variant="subtle" unifiedSize="sm" onClick={onRemove}>Remove from app</Button>
		{/if}
	</div>
</div>
