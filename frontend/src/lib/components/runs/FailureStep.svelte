<script lang="ts">
	import { Button } from '$lib/components/common'
	import type { RunFailure } from '../flows/testing/iterationRun'

	let { failure, onInspect }: { failure: RunFailure; onInspect?: () => void } = $props()
	const name = $derived(failure.summary || `step ${failure.id}`)
</script>

<span>at</span>
{#if onInspect}
	<Button
		variant="subtle"
		unifiedSize="2xs"
		tone="error"
		wrapperClasses="min-w-0 max-w-full"
		btnClasses="h-auto min-h-6 text-left"
		title={failure.summary
			? `Open step ${failure.id} · ${failure.summary}`
			: `Open step ${failure.id}`}
		onClick={onInspect}
	>
		<span class="min-w-0 break-words underline">{name}</span>
	</Button>
{:else}
	<span class="min-w-0 break-words">{name}</span>
{/if}
{#if failure.iteration}
	{@const position = `${failure.iteration.index + 1}${failure.items ? ` of ${failure.items}` : ''}`}
	{@const parent = failure.innerItemLabel && failure.itemLabel}
	<span class="min-w-0 break-words font-normal text-primary">
		<span class="hidden sm:inline">{'· '}</span>{parent
			? `${parent} (${position})`
			: `Iteration ${position}`}
	</span>
{/if}
