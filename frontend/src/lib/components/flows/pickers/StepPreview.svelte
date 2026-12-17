<script lang="ts">
	import { loadStepDetails } from './stepDetails'

	interface Props {
		data?: {
			stepResult?: string
			stepTitle?: string
			stepPath?: string
			stepKind?: string
			stepDescription?: string
		}
		onRestore: (key: string) => void
		keyboardExpanded?: boolean
		workspace: string
		hubCode?: boolean
	}

	let { data, onRestore, keyboardExpanded, workspace, hubCode }: Props = $props()

	// Crossing rows to reach the card must keep the preview and Enter on the same step.
	let lastViewed: string | undefined
	let hovered = $state(false)
	$effect(() => {
		const key = data?.stepResult
		const timer = setTimeout(() => (lastViewed = key), 110)
		return () => clearTimeout(timer)
	})
	type Details = Awaited<ReturnType<typeof loadStepDetails>>
	const cache = new Map<string, Details>()
	const path = $derived(data?.stepPath)
	const kind = $derived(data?.stepKind)
	let details = $state<Details>()
	let loading = $state(false)

	$effect(() => {
		const target = path
		const source = kind
		const ws = workspace
		details = undefined
		loading = false
		if (!target || !ws || (source !== 'hub' && source !== 'flow' && source !== 'script')) return
		// The Hub schema endpoint also returns the source code.
		if (source === 'hub' && !hubCode) return

		const key = `${ws}/${source}/${target}`
		if (cache.has(key)) {
			details = cache.get(key)
			return
		}
		loading = true
		let active = true
		const timer = setTimeout(async () => {
			try {
				const result = await loadStepDetails(source, target, ws)
				if (active) {
					cache.set(key, result)
					details = result
				}
			} catch {
				// The catalog summary remains available if a deployed version cannot be read.
			} finally {
				if (active) loading = false
			}
		}, 140)
		return () => {
			active = false
			clearTimeout(timer)
		}
	})

	const description = $derived(data?.stepDescription?.trim() || details?.description)
	const expanded = $derived(!!hovered || !!keyboardExpanded)
	const showPath = $derived(!!path && path !== data?.stepTitle && (kind !== 'hub' || expanded))
</script>

<div
	data-step-details
	class="relative mt-1 h-20 w-full"
	role="status"
	aria-atomic="true"
	aria-keyshortcuts="PageDown PageUp"
	onpointerenter={() => {
		hovered = true
		if (lastViewed && lastViewed !== data?.stepResult) onRestore(lastViewed)
	}}
	onpointerleave={() => (hovered = false)}
>
	<div
		class="absolute inset-x-0 bottom-0 min-h-full rounded-lg bg-surface-tertiary pl-3 pr-8 py-1.5 text-xs leading-4 text-tertiary flex flex-col gap-0.5 break-words {expanded
			? 'z-10 max-h-[min(16rem,50vh)] overflow-y-auto shadow-sm'
			: 'h-full overflow-hidden'}"
	>
		{#if !data}
			<div>Hover or use the arrow keys to preview a step.</div>
		{:else}
			<div class="shrink-0 font-medium text-primary" class:truncate={!expanded}
				>{data.stepTitle}</div
			>
			{#if showPath}
				<div class="shrink-0 text-2xs leading-[14px]" class:truncate={!expanded}>{path}</div>
			{/if}
			{#if description}
				<div
					class="shrink-0 whitespace-pre-line {expanded
						? ''
						: showPath
							? 'line-clamp-2'
							: 'line-clamp-3'}">{description}</div
				>
			{/if}
			{#if details?.inputs}
				<div class="min-h-0 text-2xs leading-4" class:truncate={!expanded}>
					{#if details.inputs.length}
						<span>{details.required ? 'Required inputs' : 'Inputs'}</span>
						{#each details.inputs as input (input)}
							<code class="bg-surface-secondary ml-1 px-1 rounded">{input}</code>
						{/each}
					{:else}
						No inputs
					{/if}
				</div>
			{:else if !description}
				<div>{loading ? 'Loading details…' : 'No additional details available.'}</div>
			{/if}
		{/if}
	</div>
</div>
